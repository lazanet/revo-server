//! News providers, and the rule that reads never leave the process.

use std::time::{Duration, Instant};

use pes_era_fixedbinary::ids;
use pes_proto::{Packet, Title};
use pes_runtime::{PacketBuf, TitleProfile};
use pes_service_gate::config::NEWS_TITLE_LEN;
use pes_service_gate::provider::{NewsError, NewsProvider};
use pes_service_gate::{
    ChainNews, FileNews, FixedClock, NewsConfig, NewsFeed, NewsItem, NewsProfile, Refresher,
    StaticNews,
};

const T: u32 = 1_632_733_000;

/// A provider whose every call is recorded, so a test can prove the request path
/// never reaches it.
#[derive(Default)]
struct Counting {
    calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    items: Vec<NewsItem>,
    fail: bool,
}

impl NewsProvider for Counting {
    fn fetch(&mut self) -> Result<Vec<NewsItem>, NewsError> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.fail {
            return Err(NewsError::Unavailable("down".into()));
        }
        Ok(self.items.clone())
    }

    fn refresh_interval(&self) -> Duration {
        Duration::from_secs(60)
    }
}

fn news_titles(profile: &NewsProfile<FixedClock>) -> Vec<String> {
    let mut out = PacketBuf::new();
    profile.handle_directly(
        &Packet {
            id: ids::NEWS_GET,
            count: 1,
            body: vec![],
        },
        &mut out,
    );
    (0..out.len())
        .filter_map(|i| out.get(i))
        .filter(|(id, _)| *id == 0x200a)
        .map(|(_, body)| {
            let title = &body[25..25 + NEWS_TITLE_LEN];
            String::from_utf8_lossy(title.split(|b| *b == 0).next().unwrap()).into_owned()
        })
        .collect()
}

fn profile_with(feed: NewsFeed) -> NewsProfile<FixedClock> {
    let config = NewsConfig::single_host(Title::Pes6, "192.0.2.10", "S", 1, 2, 3);
    NewsProfile::with_feed(Title::Pes6, config, feed, FixedClock(T))
}

#[test]
fn a_request_never_reaches_the_provider() {
    // The rule this design exists for. A client asking for news must not cause a
    // file read, a query or an HTTP request; it reads a snapshot somebody else
    // refreshed.
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let provider = Counting {
        calls: calls.clone(),
        items: vec![NewsItem::new("Hello", "body")],
        fail: false,
    };
    let feed = NewsFeed::default();
    let mut refresher = Refresher::new(provider, feed.clone());
    refresher.refresh_now().expect("first fetch");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

    let profile = profile_with(feed);
    for _ in 0..50 {
        assert_eq!(news_titles(&profile), vec!["Hello"]);
    }
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "fifty requests must not have touched the provider",
    );
}

#[test]
fn a_refresh_is_visible_without_rebuilding_the_profile() {
    // The point of the whole module: an operator changes the message of the day
    // and connected-to servers pick it up without a restart.
    let feed = NewsFeed::new(vec![NewsItem::new("Before", "x")]);
    let profile = profile_with(feed.clone());
    assert_eq!(news_titles(&profile), vec!["Before"]);

    feed.set(vec![NewsItem::new("After", "y")]);
    assert_eq!(news_titles(&profile), vec!["After"]);
}

#[test]
fn a_failing_provider_serves_the_last_good_news_rather_than_none() {
    // Empty news is a visible regression for every player who connects. A source
    // being briefly unreachable is not a reason to inflict it.
    let feed = NewsFeed::default();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut refresher = Refresher::new(
        Counting {
            calls: calls.clone(),
            items: vec![NewsItem::new("Good", "x")],
            fail: false,
        },
        feed.clone(),
    );
    refresher.refresh_now().unwrap();

    let profile = profile_with(feed.clone());
    assert_eq!(news_titles(&profile), vec!["Good"]);

    // Now break it.
    let mut broken = Refresher::new(
        Counting {
            calls,
            items: vec![],
            fail: true,
        },
        feed.clone(),
    );
    assert!(broken.refresh_now().is_err());
    assert_eq!(broken.consecutive_failures(), 1);
    assert_eq!(news_titles(&profile), vec!["Good"], "stale beats empty");
}

#[test]
fn the_refresher_respects_the_interval() {
    let feed = NewsFeed::default();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut r = Refresher::new(
        Counting {
            calls: calls.clone(),
            items: vec![NewsItem::new("A", "")],
            fail: false,
        },
        feed,
    );

    let t0 = Instant::now();
    assert!(r.tick(t0), "the first tick always fetches");
    assert!(!r.tick(t0 + Duration::from_secs(1)), "too soon");
    assert!(!r.tick(t0 + Duration::from_secs(59)), "still too soon");
    assert!(r.tick(t0 + Duration::from_secs(61)), "interval elapsed");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[test]
fn a_success_clears_the_failure_count() {
    let feed = NewsFeed::default();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut r = Refresher::new(
        Counting {
            calls: calls.clone(),
            items: vec![],
            fail: true,
        },
        feed.clone(),
    );
    assert!(r.refresh_now().is_err());
    assert!(r.refresh_now().is_err());
    assert_eq!(r.consecutive_failures(), 2);

    let mut ok = Refresher::new(
        Counting {
            calls,
            items: vec![NewsItem::new("A", "")],
            fail: false,
        },
        feed,
    );
    ok.refresh_now().unwrap();
    assert_eq!(ok.consecutive_failures(), 0);
}

// --- The file provider -----------------------------------------------------

#[test]
fn the_file_format_splits_on_a_rule_line() {
    let items = FileNews::parse(
        "Maintenance\nDown Sunday 14:00 UTC\nfor about an hour.\n---\nNew season\nDivision resets are live.\n",
    );
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].title, "Maintenance");
    assert_eq!(items[0].text, "Down Sunday 14:00 UTC\nfor about an hour.");
    assert_eq!(items[1].title, "New season");
    assert_eq!(items[1].text, "Division resets are live.");
}

#[test]
fn a_single_item_needs_no_rule_line() {
    let items = FileNews::parse("Welcome\nHave fun.");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Welcome");
    assert_eq!(items[0].text, "Have fun.");
}

#[test]
fn a_title_with_no_body_is_still_an_item() {
    // An operator posting a one-line notice should get a one-line notice, not
    // nothing.
    let items = FileNews::parse("Server back up");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Server back up");
    assert_eq!(items[0].text, "");
}

#[test]
fn leading_blank_lines_do_not_become_an_empty_title() {
    let items = FileNews::parse("\n\n  \nReal title\nbody\n");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Real title");
}

#[test]
fn an_empty_file_yields_no_items_rather_than_one_blank_one() {
    assert!(FileNews::parse("").is_empty());
    assert!(FileNews::parse("\n\n\n").is_empty());
    assert!(FileNews::parse("---\n---\n").is_empty());
}

#[test]
fn windows_line_endings_do_not_leak_into_the_title() {
    // The file will be edited on Windows as often as not, and a stray carriage
    // return in a fixed-width title field is exactly the kind of byte that shows
    // up as a client rendering garbage.
    let items = FileNews::parse("Title\r\nbody line\r\n");
    assert_eq!(items[0].title, "Title");
    assert_eq!(items[0].text, "body line");
}

#[test]
fn a_missing_file_is_an_error_rather_than_empty_news() {
    // Distinguishing these matters: empty news is a valid answer, a missing file
    // is a misconfiguration, and only the second should show up as a failure.
    let mut p = FileNews::new("/nonexistent/motd.txt");
    assert!(p.fetch().is_err());
}

#[test]
fn the_file_provider_reads_what_is_on_disk() {
    let dir = std::env::temp_dir().join(format!("pes-news-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("motd.txt");
    std::fs::write(&path, "First\nhello\n---\nSecond\nworld\n").unwrap();

    let mut p = FileNews::new(&path);
    let items = p.fetch().unwrap();
    assert_eq!(items.len(), 2);

    // And picks up an edit without being rebuilt.
    std::fs::write(&path, "Only one now\ntext\n").unwrap();
    assert_eq!(p.fetch().unwrap().len(), 1);

    std::fs::remove_dir_all(&dir).ok();
}

// --- Chaining --------------------------------------------------------------

#[test]
fn a_chain_falls_through_a_failing_source() {
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut chain = ChainNews::new(vec![
        Box::new(Counting {
            calls: calls.clone(),
            items: vec![],
            fail: true,
        }),
        Box::new(StaticNews::new(vec![NewsItem::new("Fallback", "x")])),
    ]);
    assert_eq!(chain.fetch().unwrap()[0].title, "Fallback");
}

#[test]
fn a_chain_falls_through_a_source_with_nothing_to_say() {
    // An empty answer is real rather than a failure, but it should not silence
    // the next source in the chain.
    let mut chain = ChainNews::new(vec![
        Box::new(StaticNews::new(vec![])),
        Box::new(StaticNews::new(vec![NewsItem::new("Second", "x")])),
    ]);
    assert_eq!(chain.fetch().unwrap()[0].title, "Second");
}

#[test]
fn a_chain_where_everything_fails_reports_a_failure() {
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut chain = ChainNews::new(vec![
        Box::new(Counting {
            calls: calls.clone(),
            items: vec![],
            fail: true,
        }),
        Box::new(Counting {
            calls,
            items: vec![],
            fail: true,
        }),
    ]);
    assert!(chain.fetch().is_err(), "a total outage must be visible");
}

#[test]
fn a_chain_of_empty_sources_is_empty_rather_than_an_error() {
    let mut chain = ChainNews::new(vec![
        Box::new(StaticNews::new(vec![])),
        Box::new(StaticNews::new(vec![])),
    ]);
    assert_eq!(chain.fetch().unwrap().len(), 0);
}

#[test]
fn a_chain_refreshes_as_often_as_its_most_eager_link() {
    let chain = ChainNews::new(vec![
        Box::new(StaticNews::new(vec![])),
        Box::new(FileNews::new("/tmp/x").with_interval(Duration::from_secs(5))),
    ]);
    assert_eq!(chain.refresh_interval(), Duration::from_secs(5));
}

// --- Defaults --------------------------------------------------------------

#[test]
fn the_static_provider_is_the_default_and_never_re_reads() {
    let mut p = StaticNews::new(vec![NewsItem::new("A", "x")]);
    assert_eq!(p.fetch().unwrap().len(), 1);
    assert!(
        p.refresh_interval() > Duration::from_secs(365 * 86_400),
        "a fixed list has nothing to re-read",
    );
}

#[test]
fn a_profile_built_the_simple_way_still_serves_its_config_news() {
    // The existing constructor must keep working: a deployment with a fixed
    // message should not have to learn about feeds.
    let config = NewsConfig::single_host(Title::Pes6, "192.0.2.10", "S", 1, 2, 3)
        .with_news(vec![NewsItem::new("Static", "x")]);
    let profile = NewsProfile::new(Title::Pes6, config, FixedClock(T));
    assert_eq!(news_titles(&profile), vec!["Static"]);
}

#[test]
fn a_feed_shared_between_profiles_updates_both() {
    // Each connection task holds its own profile, so a refresh has to reach all
    // of them rather than only the one that was rebuilt.
    let feed = NewsFeed::new(vec![NewsItem::new("Before", "x")]);
    let a = profile_with(feed.clone());
    let b = profile_with(feed.clone());

    feed.set(vec![NewsItem::new("After", "y")]);
    assert_eq!(news_titles(&a), vec!["After"]);
    assert_eq!(news_titles(&b), vec!["After"]);
}
