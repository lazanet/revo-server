//! Router tests for the public community pages (`web_site`).

use super::*;

fn text(r: &HttpResponse) -> String {
    String::from_utf8_lossy(&r.body).into_owned()
}

#[test]
fn the_status_json_has_its_shape_and_sets_no_cookie() {
    let app = public_stats_app(true);
    let r = app.route(&get("/status"));
    assert_eq!(r.status, 200);
    assert!(r.headers.iter().all(|(n, _)| n != "Set-Cookie"));
    let v = json_of(&r);
    for key in [
        "status",
        "uptimeSeconds",
        "build",
        "players",
        "matches",
        "queue",
        "relays",
    ] {
        assert!(v.get(key).is_some(), "{key}: {v}");
    }
    assert_eq!(v["players"]["online"], 0);
    assert_eq!(v["players"]["peak"], 0);
    // The fixture's board has one room with a match under way.
    assert_eq!(v["matches"]["inProgress"], 1);
    assert_eq!(v["relays"]["configured"], 0);
    assert!(v["build"]["version"].is_string());
    assert!(!text(&r).contains("127.0.0.1"));
}

#[test]
fn the_status_follows_the_worlds_publishes_and_the_peak_stays() {
    let app = public_stats_app(true);
    let now = crate::ops::unix_now();
    let player = |id: i32| online_player(id, "someone", Title::Pes5);
    app.live_feed
        .observe_queue(&[], &[player(1), player(2), player(3)], now);
    app.live_feed.observe_queue(&[], &[player(1)], now);
    let v = json_of(&app.route(&get("/status")));
    assert_eq!(v["status"], "ok");
    assert_eq!(v["players"]["online"], 1);
    assert_eq!(v["players"]["peak"], 3);
}

#[test]
fn the_status_is_not_served_unless_public_stats_is_on() {
    let off = public_stats_app(false);
    assert_ne!(off.route(&get("/status")).status, 200);
}

#[test]
fn the_live_page_opens_with_the_status_block() {
    let app = public_stats_app(true);
    let page = text(&app.route(&get("/live")));
    for needle in [
        "Players online",
        "Uptime",
        "Matches in progress",
        "Waiting for a match",
        "Relays up",
    ] {
        assert!(page.contains(needle), "{needle}");
    }
}

fn ids(v: &serde_json::Value) -> Vec<i64> {
    v["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_i64().unwrap())
        .collect()
}

/// The fixture's match plus four stored later: five in all, newest 964.
fn five_matches() -> (WebApp, Arc<Mutex<pes_storage_sqlite::SqliteStorage>>) {
    let (app, storage) = public_stats_app_and_storage(true);
    for (i, id) in (960u64..964).enumerate() {
        store_keyvalue_match(
            &storage,
            id,
            "pes2021",
            (7000 + i as i32 * 2, &format!("home{i}")),
            (7001 + i as i32 * 2, &format!("away{i}")),
            (2, 1),
        );
    }
    (app, storage)
}

#[test]
fn finished_matches_page_through_the_whole_history() {
    let (app, _storage) = five_matches();
    let page = |q: &str| json_of(&app.route(&get_with_query("/matches/history", q)));
    let first = page("limit=2");
    assert_eq!(first["perPage"], 2);
    assert_eq!(first["page"], 0);
    assert_eq!(first["hasMore"], true);
    assert_eq!(first["total"], 5);
    let ids0 = ids(&first);
    assert_eq!(ids0.len(), 2);
    assert!(ids0[0] > ids0[1], "newest first: {ids0:?}");
    let second = page("limit=2&page=1");
    let third = page("limit=2&page=2");
    assert_eq!(ids(&second).len(), 2);
    assert_eq!(ids(&third).len(), 1);
    assert_eq!(second["hasMore"], true);
    assert_eq!(third["hasMore"], false);
    let mut all: Vec<i64> = [ids0, ids(&second), ids(&third)].concat();
    let before = all.len();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), before, "no match twice across pages");
    // Past the end: an empty page, not an error.
    let beyond = page("limit=2&page=40");
    assert!(ids(&beyond).is_empty());
    assert_eq!(beyond["hasMore"], false);
}

#[test]
fn a_narrowed_list_pages_without_a_total() {
    let (app, _storage) = five_matches();
    let v = json_of(&app.route(&get_with_query("/matches/history", "title=pes2021&limit=3")));
    assert_eq!(ids(&v).len(), 3);
    assert_eq!(v["hasMore"], true);
    assert!(v["total"].is_null());
    let none = json_of(&app.route(&get_with_query("/matches/history", "player=nobodyhere")));
    assert!(ids(&none).is_empty());
    assert_eq!(none["hasMore"], false);
    // The limit is clamped, never zero and never over a page's maximum.
    let zero = json_of(&app.route(&get_with_query("/matches/history", "limit=0")));
    assert_eq!(zero["perPage"], 1);
    let big = json_of(&app.route(&get_with_query("/matches/history", "limit=100000")));
    assert_eq!(big["perPage"], 100);
}

#[test]
fn a_finished_match_names_its_mode_and_time_since_full_time() {
    let (app, storage) = public_stats_app_and_storage(true);
    use pes_storage::Storage as _;
    let record: pes_world::records::MatchRecord = serde_json::from_value(serde_json::json!({
        "match_id": 970, "date": 1_700_000_500, "ranked": false,
        "home": { "profile": 7100, "name": "casualone", "team": 101, "goals": [1, 0, 0, 0, 0] },
        "away": { "profile": 7101, "name": "casualtwo", "team": 9, "goals": [0, 0, 0, 0, 0] },
        "winner": "Home", "reason": "Normal", "abandoned_by": null, "last_period": "SecondHalf",
        "extra": { "scorers": [
            { "side": "Home", "period": "FirstHalf", "clock": 23, "player": 7100, "own_goal": false }
        ] },
    }))
    .unwrap();
    storage
        .lock()
        .unwrap()
        .apply(
            970,
            &[
                Event::ProfileTitled {
                    profile: ProfileId(7100),
                    title: "pes2009".into(),
                },
                Event::MatchCompleted {
                    match_id: pes_world::MatchId(970),
                    home: ProfileId(7100),
                    away: ProfileId(7101),
                    score: (1, 0),
                    record: Some(Box::new(record)),
                },
            ],
        )
        .unwrap();
    let v = json_of(&app.route(&get("/matches/history")));
    let m = &v["matches"][0];
    assert_eq!(m["id"], 970);
    assert_eq!(m["mode"], "friendly");
    assert_eq!(m["ranked"], false);
    assert!(m["endedAgoSeconds"].as_i64().unwrap() > 0);
    assert_eq!(m["scorers"][0]["clock"], 23);
    let page = text(&app.route(&get("/matches")));
    assert!(page.contains("Friendly"), "{page}");
    assert!(page.contains(" ago)"), "{page}");
    assert!(
        page.contains("casualone 23&#39;") || page.contains("casualone 23'"),
        "{page}"
    );
    // A title that stores no scorer leaves the column empty, not invented.
    let fixture = v["matches"][1].clone();
    assert!(fixture.get("scorers").is_none(), "{fixture}");
}

#[test]
fn the_matches_page_links_older_and_newer_pages() {
    let (app, _storage) = five_matches();
    let first = text(&app.route(&get_with_query("/matches", "limit=2")));
    assert!(
        first.contains("Older") && !first.contains("Newer"),
        "{first}"
    );
    assert!(first.contains("page=1"), "{first}");
    let last = text(&app.route(&get_with_query("/matches", "limit=2&page=2")));
    assert!(last.contains("Newer") && !last.contains("Older"), "{last}");
}

#[test]
fn live_matches_list_the_room_being_played() {
    let app = public_stats_app(true);
    let v = json_of(&app.route(&get("/matches/live")));
    assert_eq!(v["total"], 1);
    assert_eq!(v["hasMore"], false);
    let m = &v["matches"][0];
    assert_eq!(m["room"], "Final");
    assert_eq!(m["platform"], "PC");
    assert_eq!(m["scoreHome"], 1);
    assert_eq!(m["scoreAway"], 0);
    assert_eq!(m["homeMembers"][0], "Player1");
    assert!(["ranked", "friendly"].contains(&m["mode"].as_str().unwrap()));
    // Another title's filter leaves nothing, and a page past the end is empty.
    let other = json_of(&app.route(&get_with_query("/matches/live", "title=pes6")));
    assert_eq!(other["total"], 0);
    let beyond = json_of(&app.route(&get_with_query("/matches/live", "page=9&limit=5")));
    assert!(beyond["matches"].as_array().unwrap().is_empty());
    assert_eq!(beyond["hasMore"], false);
    let page = text(&app.route(&get("/live/matches")));
    assert!(page.contains("Player1") && page.contains("Final"), "{page}");
    assert!(!page.contains("127.0.0.1"));
    assert_ne!(
        public_stats_app(false).route(&get("/matches/live")).status,
        200
    );
}

#[test]
fn the_leaderboard_json_lists_each_title_and_pages() {
    let (app, storage) = public_stats_app_and_storage(true);
    for (i, id) in (960u64..963).enumerate() {
        store_keyvalue_match(
            &storage,
            id,
            "pes2021",
            (8000 + i as i32 * 2, &format!("kvhome{i}")),
            (8001 + i as i32 * 2, &format!("kvaway{i}")),
            (3, 0),
        );
    }
    let all = json_of(&app.route(&get("/leaderboard.json")));
    assert!(all["total"].as_u64().unwrap() >= 8);
    assert!(all["players"][0]["rank"].is_number());
    let pes5 = json_of(&app.route(&get_with_query("/leaderboard.json", "title=pes5")));
    assert_eq!(pes5["total"], 2);
    assert_eq!(pes5["players"][0]["name"], "Player1");
    assert!(pes5["players"][0]["country"].is_null());
    let kv = json_of(&app.route(&get_with_query(
        "/leaderboard.json",
        "title=pes2021&limit=4",
    )));
    assert_eq!(kv["total"], 6);
    assert_eq!(kv["players"].as_array().unwrap().len(), 4);
    assert_eq!(kv["hasMore"], true);
    let beyond = json_of(&app.route(&get_with_query(
        "/leaderboard.json",
        "title=pes2021&page=50",
    )));
    assert!(beyond["players"].as_array().unwrap().is_empty());
    let nobody = json_of(&app.route(&get_with_query(
        "/leaderboard.json",
        "title=pes5&division=zzz",
    )));
    assert_eq!(nobody["total"], 0);
    let nowhere = json_of(&app.route(&get_with_query("/leaderboard.json", "title=nothing")));
    assert_eq!(nowhere["total"], 0);
}

#[test]
fn the_leaderboard_page_has_a_table_per_title_and_filters() {
    let app = public_stats_app(true);
    let page = text(&app.route(&get("/leaderboard")));
    assert!(
        page.contains("Player1") && page.contains("<th>Country</th>"),
        "{page}"
    );
    assert!(page.contains("name=\"division\""), "{page}");
    let one = text(&app.route(&get_with_query("/leaderboard", "title=pes5&country=rs")));
    assert!(one.contains("No ranked players yet"), "{one}");
    assert!(!one.contains("127.0.0.1"));
    assert_ne!(
        public_stats_app(false).route(&get("/leaderboard")).status,
        200
    );
    assert_ne!(
        public_stats_app(false)
            .route(&get("/leaderboard.json"))
            .status,
        200
    );
}

/// An app serving PES 2013 and PES 2014 with the public pages on, and a
/// store of Master League clubs.
fn ml_app() -> (WebApp, pes_era_keyvalue::player_settings::PlayerSettings) {
    ml_app_with(true)
}

fn ml_app_with(public: bool) -> (WebApp, pes_era_keyvalue::player_settings::PlayerSettings) {
    app_for(
        "[[titles]]\ntitle = \"pes2013\"\n[[titles]]\ntitle = \"pes2014\"\n",
        public,
    )
}

/// An app on `toml` with a club store; the public pages on or off.
fn app_for(
    toml: &str,
    public: bool,
) -> (WebApp, pes_era_keyvalue::player_settings::PlayerSettings) {
    let mut config = Config::from_toml(toml).unwrap();
    config.web.public_stats = public;
    let settings = pes_era_keyvalue::player_settings::PlayerSettings::default();
    let app = WebApp::new(
        Arc::new(Mutex::new(SqliteIdentity::in_memory().unwrap())),
        None,
        None,
        Arc::new(config),
        SteamVerifyMode::None,
        Arc::new(crate::steam_verify::FakeSteamProfileFetcher::default()),
        Arc::new(crate::steam_openid::FakeSteamOpenIdVerifier::default()),
        crate::web_content::AnnouncementsAdmin::in_memory(),
    )
    .with_clubs(crate::web_clubs::ClubsView {
        settings: settings.clone(),
        names: crate::web_clubs::ClubNames::new(&Default::default(), None),
    });
    (app, settings)
}

fn save_club(
    settings: &pes_era_keyvalue::player_settings::PlayerSettings,
    pid: i64,
    title: Title,
    name: &str,
    trades: &[(i64, bool, i64, i64)],
    signed_now: &[i64],
) {
    use pes_era_keyvalue::pes2013_ml::{Club, Trade, CLUB_KEY, PES2014_CLUB_KEY};
    let mut club = Club {
        name: name.into(),
        ..Default::default()
    };
    for (date, sold, gameplayer_id, price) in trades {
        club.trades.push(Trade {
            date: *date,
            sold: *sold,
            gameplayer_id: *gameplayer_id,
            price: *price,
        });
    }
    let now = crate::ops::unix_now();
    for id in signed_now {
        club.note_signing(now, *id);
    }
    let key = if title == Title::Pes2014 {
        PES2014_CLUB_KEY
    } else {
        CLUB_KEY
    };
    settings.save(pid, key, club.to_fields());
    settings.tag_title(pid, title.as_str());
}

#[test]
fn the_transfer_centre_lists_signings_and_releases_and_the_window() {
    let (app, settings) = ml_app();
    let now = crate::ops::unix_now();
    save_club(
        &settings,
        1,
        Title::Pes2013,
        "Harbour FC",
        &[
            (now - 600, false, 11, 100_000),
            (now - 60, true, 12, 90_000),
        ],
        &[11, 13, 14],
    );
    save_club(
        &settings,
        2,
        Title::Pes2014,
        "Dock United",
        &[(now - 3_000, false, 21, 7)],
        &[21],
    );
    let v = json_of(&app.route(&get("/transfers/recent")));
    assert_eq!(v["total"], 3);
    assert_eq!(v["transfers"][0]["type"], "release");
    assert_eq!(v["transfers"][0]["club"], "Harbour FC");
    assert_eq!(v["transfers"][0]["player"], "Player 12");
    assert_eq!(v["transfers"][0]["fee"], 90_000);
    assert!(v["transfers"][0]["positions"].is_null());
    assert_eq!(v["transfers"][2]["feeUnit"], "capacity");
    let w = &v["window"];
    assert_eq!(w["limitPerClub"], 10);
    assert_eq!(w["clubs"], 2);
    assert_eq!(w["signingsUsed"], 4);
    assert_eq!(w["closestToLimit"][0]["club"], "Harbour FC");
    assert_eq!(w["closestToLimit"][0]["used"], 3);
    assert!(w["endsInSeconds"].as_i64().unwrap() > 0);
    // Signings only, one game, and the page.
    let signings = json_of(&app.route(&get_with_query("/transfers/recent", "type=signing")));
    assert_eq!(signings["total"], 2);
    let one = json_of(&app.route(&get_with_query("/transfers/recent", "title=pes2014")));
    assert_eq!(one["total"], 1);
    assert_eq!(one["window"]["clubs"], 1);
    let page = text(&app.route(&get("/transfers")));
    for needle in [
        "Harbour FC",
        "Dock United",
        "Signing",
        "Release",
        "Signing window",
        "3 of 10",
    ] {
        assert!(page.contains(needle), "{needle}: {page}");
    }
    let beyond = json_of(&app.route(&get_with_query("/transfers/recent", "page=7&limit=2")));
    assert!(beyond["transfers"].as_array().unwrap().is_empty());
    assert_eq!(beyond["hasMore"], false);
}

#[test]
fn the_transfer_centre_is_empty_without_clubs_and_absent_without_a_master_league() {
    let (app, _settings) = ml_app();
    let v = json_of(&app.route(&get("/transfers/recent")));
    assert_eq!(v["total"], 0);
    assert_eq!(v["window"]["clubs"], 0);
    assert!(text(&app.route(&get("/transfers"))).contains("No signings or releases yet"));
    // PES 2013 only: PES 2014's filter is no Master League here.
    let none = app.route(&get_with_query("/transfers/recent", "title=pes2011"));
    assert_eq!(none.status, 404);
    // A deployment serving no Master League title has no such page.
    let plain = public_stats_app(true);
    assert_eq!(plain.route(&get("/transfers")).status, 404);
    assert_eq!(plain.route(&get("/transfers/recent")).status, 404);
    // And nothing is shown with the public pages off.
    let (off, _) = ml_app_with(false);
    assert_ne!(off.route(&get("/transfers")).status, 200);
    assert_ne!(off.route(&get("/transfers/recent")).status, 200);
}

fn connect_app(toml: &str) -> WebApp {
    app_for(toml, true).0
}

#[test]
fn the_connect_paths_send_a_visitor_to_the_login() {
    let app = connect_app("[[titles]]\ntitle = \"pes2013\"\n");
    for path in ["/connect", "/connect/pes2013", "/connect/pes2013/setup.bat"] {
        let r = app.route(&get(path));
        assert_eq!(r.status, 302, "{path}");
        assert!(
            r.headers
                .iter()
                .any(|(n, v)| n == "Location" && v == "/login"),
            "{path}"
        );
    }
}

fn as_admin(app: &WebApp, cookie: &str, path: &str) -> HttpResponse {
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    let mut r = get_with_query(p, q);
    r.cookie = cookie.into();
    app.route(&r)
}

fn post_as(
    app: &WebApp,
    cookie: &str,
    path: &str,
    fields: &[(&str, &str)],
    csrf: Option<&str>,
) -> HttpResponse {
    let token = match csrf {
        Some(t) => t.to_string(),
        None => extract_csrf(&as_admin(app, cookie, "/account")),
    };
    let mut all = fields.to_vec();
    all.push(("csrf", &token));
    let mut r = form(path, &all);
    r.cookie = cookie.into();
    app.route(&r)
}

/// An admin app whose settings events can be read, and a player's cookie.
fn site_admin() -> (WebApp, String, String, mpsc::Receiver<Vec<Event>>) {
    let (mut app, admin) = admin_app_with_storage();
    app.config = Arc::new({
        let mut c = (*app.config).clone();
        c.web.public_stats = true;
        c
    });
    let (tx, rx) = mpsc::channel(16);
    app.events = Some(tx);
    let (player, _) = register_and_login(&app, "someone", "playerpass1");
    (app, admin, player, rx)
}

fn apply_settings(app: &WebApp, rx: &mut mpsc::Receiver<Vec<Event>>) -> Vec<Event> {
    use pes_storage::Storage as _;
    let mut all = Vec::new();
    while let Ok(batch) = rx.try_recv() {
        all.extend(batch);
    }
    app.storage
        .as_ref()
        .unwrap()
        .lock()
        .unwrap()
        .apply(1, &all)
        .unwrap();
    all
}

const SAVE: &[(&str, &str)] = &[
    (
        "rules",
        "# Fair play\n\nBe **kind**.\n\n- No cheating\n- No <script>alert(1)</script>",
    ),
    (
        "faq",
        "How do I join?\nUse the [connect page](https://example.org/join).",
    ),
    ("support", "Write to [us](javascript:alert(1)) any time."),
    ("community_url", "https://example.org/community"),
    ("community_label", "Chat"),
];

#[test]
fn the_site_pages_are_admin_only_and_need_a_matching_token() {
    let (app, admin, player, mut rx) = site_admin();
    assert_eq!(as_admin(&app, &admin, "/admin/site").status, 200);
    assert_eq!(as_admin(&app, &player, "/admin/site").status, 403);
    let visitor = app.route(&get("/admin/site"));
    assert_eq!(
        (visitor.status, location(&visitor)),
        (302, "/login".to_string())
    );
    // A player and a visitor cannot save, and a wrong token saves nothing.
    assert_eq!(
        post_as(&app, &player, "/admin/site", SAVE, None).status,
        403
    );
    let bad = post_as(&app, &admin, "/admin/site", SAVE, Some("wrong"));
    assert_eq!(bad.status, 403);
    let mut anon = form("/admin/site", SAVE);
    anon.cookie = String::new();
    let refused = app.route(&anon);
    assert!(matches!(refused.status, 302 | 403), "{}", refused.status);
    assert_ne!(location(&refused), "/admin/site?done=save");
    assert!(
        apply_settings(&app, &mut rx).is_empty(),
        "nothing was stored"
    );
}

#[test]
fn an_admin_edits_the_pages_and_the_public_shows_them_safely() {
    let (app, admin, _player, mut rx) = site_admin();
    for path in ["/rules", "/faq", "/support"] {
        assert!(
            text(&app.route(&get(path))).contains("Nothing here yet"),
            "{path}"
        );
    }
    let saved = post_as(&app, &admin, "/admin/site", SAVE, None);
    assert_eq!(saved.status, 302);
    assert_eq!(location(&saved), "/admin/site?done=save");
    let events = apply_settings(&app, &mut rx);
    assert_eq!(events.len(), 5);
    assert!(events
        .iter()
        .all(|e| matches!(e, Event::SettingSaved { key, .. } if key.starts_with("site."))));
    assert!(audit_actions(&app).contains(&"site-pages".to_string()));
    let rules = text(&app.route(&get("/rules")));
    for needle in [
        "<h2>Fair play</h2>",
        "<strong>kind</strong>",
        "<ul><li>No cheating</li>",
        "&lt;script&gt;",
    ] {
        assert!(rules.contains(needle), "{needle}: {rules}");
    }
    assert!(!rules.contains("<script>alert"), "{rules}");
    let faq = text(&app.route(&get("/faq")));
    assert!(
        faq.contains("<a href=\"https://example.org/join\""),
        "{faq}"
    );
    assert!(faq.contains("How do I join?<br>Use the"), "{faq}");
    // A link that is not http or https stays text.
    let support = text(&app.route(&get("/support")));
    assert!(!support.contains("href=\"javascript"), "{support}");
    assert!(support.contains("[us](javascript:alert(1))"), "{support}");
    // The community link is in the menu of every public page.
    let home = text(&app.route(&get("/")));
    assert!(
        home.contains("<a href=\"https://example.org/community\" rel=\"noopener\">Chat</a>"),
        "{home}"
    );
    // The admin form shows the stored values.
    let form_page = text(&as_admin(&app, &admin, "/admin/site"));
    assert!(
        form_page.contains("Fair play") && form_page.contains("example.org/community"),
        "{form_page}"
    );
}

#[test]
fn bad_site_input_is_refused_and_stores_nothing() {
    let (app, admin, _player, mut rx) = site_admin();
    let with = |changes: &[(&'static str, &str)]| {
        let mut f: Vec<(&str, &str)> = SAVE.to_vec();
        for (k, v) in changes {
            f.retain(|(name, _)| name != k);
            f.push((k, v));
        }
        post_as(&app, &admin, "/admin/site", &f, None)
    };
    assert_eq!(
        with(&[("community_url", "javascript:alert(1)")]).status,
        400
    );
    assert_eq!(with(&[("community_url", "https://a b")]).status, 400);
    assert_eq!(with(&[("community_label", &"x".repeat(31))]).status, 400);
    let long = "y".repeat(crate::web_site::TEXT_MAX + 1);
    assert_eq!(with(&[("faq", &long)]).status, 400);
    assert!(apply_settings(&app, &mut rx).is_empty());
    // An empty link and label clear the menu entry.
    assert_eq!(
        with(&[("community_url", ""), ("community_label", "")]).status,
        302
    );
    apply_settings(&app, &mut rx);
    assert!(!text(&app.route(&get("/"))).contains("example.org/community"));
}

#[test]
fn the_text_renderer_escapes_and_keeps_its_marks() {
    use crate::web_site::{render_text, safe_url};
    assert_eq!(render_text("a & b"), "<p>a &amp; b</p>");
    assert_eq!(render_text("one\ntwo"), "<p>one<br>two</p>");
    assert_eq!(render_text("# T\n\n## U"), "<h2>T</h2><h3>U</h3>");
    assert_eq!(render_text("- a\n- b"), "<ul><li>a</li><li>b</li></ul>");
    assert_eq!(render_text("**open"), "<p>**open</p>");
    assert_eq!(render_text(""), "");
    assert!(safe_url("https://example.org/a?b=c").is_some());
    for bad in [
        "ftp://x.org",
        "https://",
        "https://a\"b",
        "https://a b",
        "//x.org",
        "https://x.org/<",
    ] {
        assert!(safe_url(bad).is_none(), "{bad}");
    }
}

#[test]
fn the_home_page_stacks_the_sections_each_with_a_link() {
    let app = public_stats_app(true);
    let home = text(&app.route(&get("/")));
    for needle in [
        "Players online",
        "Matches in play",
        "Finished matches",
        "Leaderboard",
        "href=\"/live/matches\"",
        "href=\"/matches\"",
        "href=\"/leaderboard\"",
        "Player1",
    ] {
        assert!(home.contains(needle), "{needle}: {home}");
    }
    assert!(home.matches("View all").count() >= 3, "{home}");
    assert!(!home.contains("Transfer centre"), "no Master League here");
    assert!(!home.contains("127.0.0.1"));
    // Off, the root is the panel's redirect, as before.
    assert_eq!(public_stats_app(false).route(&get("/")).status, 302);
    // With a Master League title served the transfer centre is on it.
    let (ml, _settings) = ml_app();
    assert!(text(&ml.route(&get("/"))).contains("Transfer centre"));
    assert!(text(&ml.route(&get("/rules"))).contains("<a href=\"/transfers\">Transfers</a>"));
}
