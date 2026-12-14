//! Pages that apply to some games say which, and lists that mix games name the
//! game of each row and can be filtered to one.

use super::*;
use crate::web::ui;
use pes_proto::Title;
use pes_storage::Storage as _;
use pes_world::command::{ChatScope, Event};

#[test]
fn the_games_line_names_the_games_and_escapes() {
    assert_eq!(
        ui::games_line("PES 6 & WE 2007"),
        "<p class=\"lede\">Applies to: PES 6 &amp; WE 2007</p>"
    );
}

#[test]
fn a_stored_title_key_is_shown_as_the_game_name() {
    assert_eq!(ui::game_name("pes2013"), "PES 2013");
    assert_eq!(ui::game_name("we9"), "WE9");
    assert_eq!(ui::game_name(""), "-");
    assert_eq!(ui::game_name("pes2099"), "pes2099");
}

#[test]
fn games_present_are_unique_known_and_in_title_order() {
    let present = ui::games_present(["pes2013", "pes5", "pes2013", "", "nonsense"]);
    assert_eq!(present, vec![Title::Pes5, Title::Pes2013]);
}

#[test]
fn the_game_filter_offers_all_games_and_the_present_ones_and_keeps_parameters() {
    let html = ui::game_filter(
        "/admin/chat",
        &[Title::Pes6, Title::Pes2013],
        Some(Title::Pes2013),
        &[("q", "hello \"x\""), ("empty", "")],
    );
    assert!(
        html.contains("<option value=\"\">All games</option>"),
        "{html}"
    );
    assert!(
        html.contains("<option value=\"pes6\">PES 6</option>"),
        "{html}"
    );
    assert!(
        html.contains("<option value=\"pes2013\" selected>PES 2013</option>"),
        "{html}"
    );
    assert!(html.contains("name=\"title\""), "{html}");
    assert!(
        html.contains("<input type=\"hidden\" name=\"q\" value=\"hello &quot;x&quot;\">"),
        "{html}"
    );
    assert!(!html.contains("name=\"empty\""), "{html}");
}

fn chat(at: i64, title: &str, text: &str) -> Event {
    Event::ChatLogged {
        at,
        title: title.into(),
        scope: ChatScope::Lobby,
        lobby: LobbyId(1),
        from: ProfileId(1),
        from_name: "sender".into(),
        text: text.into(),
    }
}

fn seeded_chat() -> (WebApp, String) {
    let (app, cookie) = admin_app_with_storage();
    app.storage
        .as_ref()
        .unwrap()
        .lock()
        .unwrap()
        .apply(
            1,
            &[
                chat(1, "pes6", "alpha six"),
                chat(2, "pes2013", "beta thirteen"),
                chat(3, "pes2013", "gamma thirteen"),
            ],
        )
        .unwrap();
    (app, cookie)
}

fn query_get(app: &WebApp, cookie: &str, path: &str, query: &str) -> String {
    let mut r = get(path);
    r.query = query.into();
    r.cookie = cookie.into();
    let response = app.route(&r);
    assert_eq!(response.status, 200, "{path}?{query}");
    body(&response)
}

#[test]
fn the_chat_log_names_the_game_and_filters_to_one() {
    let (app, cookie) = seeded_chat();
    let all = query_get(&app, &cookie, "/admin/chat", "");
    for want in [
        "alpha six",
        "beta thirteen",
        "<td>PES 6</td>",
        "<td>PES 2013</td>",
        "<option value=\"\" selected>All games</option>",
        "<option value=\"pes6\">PES 6</option>",
        "<option value=\"pes2013\">PES 2013</option>",
    ] {
        assert!(all.contains(want), "{want}: {all}");
    }
    assert!(!all.contains(">pes2013<"), "no raw key in a cell");

    let one = query_get(&app, &cookie, "/admin/chat", "title=pes2013");
    assert!(one.contains("beta thirteen") && one.contains("gamma thirteen"));
    assert!(!one.contains("alpha six"), "{one}");
    assert!(
        one.contains("<option value=\"pes2013\" selected>PES 2013</option>"),
        "the choice is kept"
    );
    // One form holds the search box and the game select, so each keeps the other.
    assert_eq!(one.matches("action=\"/admin/chat\"").count(), 1, "{one}");
    let searched = query_get(&app, &cookie, "/admin/chat", "q=gamma&title=pes2013");
    assert!(searched.contains("gamma thirteen") && !searched.contains("beta thirteen"));
    assert!(searched.contains("name=\"q\" value=\"gamma\""));
    // A game nobody chatted in leaves an empty list, and an unknown one is no filter.
    let none = query_get(&app, &cookie, "/admin/chat", "title=pes2008");
    assert!(!none.contains("alpha six") && !none.contains("beta thirteen"));
    let unknown = query_get(&app, &cookie, "/admin/chat", "title=bogus");
    assert!(unknown.contains("alpha six") && unknown.contains("beta thirteen"));
}

#[test]
fn rooms_name_the_game_and_filter_to_one() {
    let (app, cookie) = admin_app_with_storage();
    for (i, title) in [Title::Pes6, Title::Pes2013].into_iter().enumerate() {
        app.rooms
            .lock()
            .unwrap()
            .push(pes_world::world::RoomSummary {
                title,
                lobby: LobbyId(1),
                lobby_name: "Open".into(),
                room: RoomId(i as i32 + 1),
                name: format!("room-of-{}", title.as_str()),
                occupants: vec!["A".into()],
                phase: pes_world::model::MatchPhase::Playing,
                score: pes_world::model::Score { home: 0, away: 0 },
                match_time: None,
                clock: 0,
                state: 0,
            });
    }
    let all = query_get(&app, &cookie, "/admin/rooms", "");
    assert!(all.contains("room-of-pes6") && all.contains("room-of-pes2013"));
    assert!(all.contains("<td>PES 2013</td>"), "{all}");
    let one = query_get(&app, &cookie, "/admin/rooms", "title=pes6");
    assert!(one.contains("room-of-pes6") && !one.contains("room-of-pes2013"));
}

#[test]
fn client_errors_name_the_game_and_filter_to_one() {
    let (app, cookie) = admin_app_with_storage();
    let errors = crate::observe::ClientErrorRing::new(10);
    let ends = crate::observe::EarlyEnds::new(10);
    for (title, code) in [("pes2017", "E17"), ("pes2021", "E21")] {
        errors.push(crate::observe::ClientError {
            at: 1,
            title: title.into(),
            player: "p".into(),
            account: None,
            source: "src".into(),
            code: code.into(),
            detail: String::new(),
        });
    }
    let app = app.with_observe(errors, ends);
    let all = query_get(&app, &cookie, "/admin/errors", "");
    assert!(all.contains("E17") && all.contains("E21"));
    assert!(all.contains("<td>PES 2017</td>"), "{all}");
    let one = query_get(&app, &cookie, "/admin/errors", "title=pes2021");
    assert!(one.contains("E21") && !one.contains("E17"), "{one}");
}

#[test]
fn problem_reports_name_the_game_and_filter_to_one() {
    let (app, cookie) = admin_app_with_storage();
    let user = app
        .identity
        .lock()
        .unwrap()
        .account_by_username("root")
        .unwrap()
        .unwrap()
        .id;
    for (title, code) in [("pes6", "C-SIX"), ("pes2013", "C-THIRTEEN")] {
        app.identity
            .lock()
            .unwrap()
            .add_problem_report(
                user,
                5,
                &pes_storage_sqlite::NewProblemReport {
                    title: title.into(),
                    error_code: code.into(),
                    player: String::new(),
                    other_player: String::new(),
                    happened: String::new(),
                    menu_path: String::new(),
                    description: "d".into(),
                },
            )
            .unwrap();
    }
    let all = query_get(&app, &cookie, "/admin/reports", "");
    assert!(all.contains("C-SIX") && all.contains("C-THIRTEEN"));
    assert!(all.contains("<td>PES 2013</td>"), "{all}");
    let one = query_get(&app, &cookie, "/admin/reports", "title=pes6");
    assert!(
        one.contains("C-SIX") && !one.contains("C-THIRTEEN"),
        "{one}"
    );
}

#[test]
fn subset_pages_say_which_games_they_apply_to() {
    let (app, cookie) = admin_app_with_storage();
    for (path, want) in [
        ("/admin/divisions", "Applies to: PES 5, WE9, PES 6"),
        ("/admin/groups", "Applies to: PES 6 and WE 2007 groups"),
        ("/admin/clubs", "Applies to: PES 2011 to PES 2021"),
        (
            "/admin/competition-reports",
            "Applies to: PES 5, WE9, PES 6 and WE 2007",
        ),
        ("/admin/matches", "Applies to: Every game"),
        ("/admin/cups", "Applies to: PES 5, WE9, PES 6 and WE 2007"),
    ] {
        let page = query_get(&app, &cookie, path, "");
        assert!(page.contains(want), "{path}: {page}");
    }
}

#[test]
fn turned_off_titles_drop_out_of_the_games_lines() {
    let we = [Title::We9, Title::We9Le, Title::We2007];
    crate::web::nav::set_hidden(&we);
    for (text, want) in [
        ("PES 5, WE9, PES 6 and WE 2007", "PES 5 and PES 6"),
        (
            "PES 5, WE9, PES 6, WE 2007, PES 2008 to PES 2013 and PES 2015 to PES 2021.",
            "PES 5, PES 6, PES 2008 to PES 2013 and PES 2015 to PES 2021.",
        ),
        (
            "PES 6 and WE 2007 groups, PES 2011 to PES 2013 communities",
            "PES 6 groups, PES 2011 to PES 2013 communities",
        ),
        (
            "Disputed results in competitions: PES 5, WE9, PES 6, WE 2007",
            "Disputed results in competitions: PES 5, PES 6",
        ),
        (
            "PES5, WE9, WE9 LE, PES6, WE2007, PES 2008",
            "PES5, PES6, PES 2008",
        ),
        ("PES 5 / WE9", "PES 5"),
    ] {
        assert_eq!(ui::without_hidden(text), want, "{text}");
    }
    // WE9 alone leaves WE9 LE.
    crate::web::nav::set_hidden(&[Title::We9]);
    assert_eq!(
        ui::without_hidden("PES 5, WE9 LE, PES 6"),
        "PES 5, WE9 LE, PES 6"
    );
    assert_eq!(ui::without_hidden("PES 5, WE9, WE9 LE"), "PES 5, WE9 LE");
    crate::web::nav::set_hidden(&[]);
    assert_eq!(ui::without_hidden("PES 5, WE9"), "PES 5, WE9");
}

#[test]
fn a_title_entry_turned_off_is_neither_served_nor_named() {
    let text = "\
[[titles]]
title = \"pes6\"

[[titles]]
title = \"we9\"
enabled = false

[[titles]]
title = \"we2007\"
enabled = false
";
    let config = crate::config::Config::from_toml(text).expect("parses");
    assert_eq!(config.titles.len(), 1);
    assert!(config.disabled(Title::We2007) && config.disabled(Title::We9));
    assert!(crate::client_config::serves_title(&config, Title::Pes6));
    assert!(!crate::client_config::serves_title(&config, Title::We2007));
    let on = crate::config::Config::from_toml("[[titles]]\ntitle = \"pes6\"\n").unwrap();
    assert!(
        crate::client_config::serves_title(&on, Title::We2007),
        "WE2007 rides on PES6"
    );

    let app = app_with(
        config,
        SteamVerifyMode::None,
        crate::steam_verify::FakeSteamProfileFetcher::default(),
    );
    let page = String::from_utf8(app.route(&get("/login")).body).unwrap();
    assert!(!page.contains("WE9") && !page.contains("WE 2007"));
}
