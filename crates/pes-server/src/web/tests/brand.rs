//! The configured server name and brand font, the flag files and the
//! country picker's no-script fallback.

use super::*;

#[test]
fn a_configured_server_name_is_the_brand_everywhere_and_the_const_is_gone() {
    let config = Config {
        server_name: "Pitch Club".into(),
        web: crate::config::WebConfig {
            public_stats: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let app = app_with(
        config,
        SteamVerifyMode::None,
        crate::steam_verify::FakeSteamProfileFetcher::default(),
    );
    for path in ["/login", "/register"] {
        let page = String::from_utf8(app.route(&get(path)).body).unwrap();
        assert!(
            page.contains("Pitch Club</span></a>") || page.contains("Pitch Club</title>"),
            "{path}"
        );
        assert!(
            page.contains("- Pitch Club</title>"),
            "{path}: {}",
            &page[..page.len().min(400)]
        );
        assert!(!page.contains("RevoServer"), "{path}");
    }
    let src = include_str!("../../web.rs");
    assert!(!src.contains(concat!("const SITE", "_NAME")));
}

#[test]
fn an_empty_brand_font_url_makes_no_external_request() {
    let config = Config {
        web: crate::config::WebConfig {
            brand_font_css: String::new(),
            ..Default::default()
        },
        ..Default::default()
    };
    let app = app_with(
        config,
        SteamVerifyMode::None,
        crate::steam_verify::FakeSteamProfileFetcher::default(),
    );
    let page = String::from_utf8(app.route(&get("/login")).body).unwrap();
    assert!(!page.contains("rel=\"stylesheet\""));
    let default = String::from_utf8(self::app().route(&get("/login")).body).unwrap();
    assert!(
        default.contains("rel=\"stylesheet\" href=\"https://fonts.cdnfonts.com/css/quickexpress\"")
    );
    assert!(default.contains(
        "<!-- Brand font: Quick Express by Gray Graphics (freeware), served by CDNFonts -->"
    ));
    assert!(default.contains("font-synthesis: none"));
    assert!(default.contains("font-weight: normal; font-style: normal"));
    assert!(default
        .contains("<link rel=\"preconnect\" href=\"https://fonts.cdnfonts.com\" crossorigin>"));
    assert!(default.contains(".brand-wait .brand-name { visibility: hidden; }"));
    assert!(default.contains("document.fonts.check("));
    assert!(!page.contains("brand-wait"));
    assert!(!page.contains("Brand font:"));
    assert!(!page.contains("font-synthesis"));
    assert!(page.contains("font-style: italic; font-weight: 800"));
}

#[test]
fn credits_is_public_and_lists_the_font_icons_and_flags() {
    for stats in [false, true] {
        let mut config = Config::default();
        config.web.public_stats = stats;
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let r = app.route(&get("/credits"));
        assert_eq!(r.status, 200);
        let page = String::from_utf8(r.body).unwrap();
        for want in [
            "Quick Express by Gray Graphics",
            "served by CDNFonts",
            "CC BY 4.0",
            "Font Awesome Free",
            "flag-icons",
            "MIT License",
        ] {
            assert!(page.contains(want), "{want}");
        }
    }
}

#[test]
fn the_info_pages_are_served_with_or_without_public_stats() {
    for stats in [false, true] {
        let mut config = Config::default();
        config.web.public_stats = stats;
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        for path in ["/rules", "/faq", "/support"] {
            assert_eq!(app.route(&get(path)).status, 200, "{path} stats={stats}");
        }
    }
}

#[test]
fn a_flag_is_served_as_a_cached_svg_and_an_unknown_code_is_404() {
    let app = app();
    let ok = app.route(&get("/static/flags/rs.svg"));
    assert_eq!(ok.status, 200);
    assert_eq!(ok.content_type, "image/svg+xml");
    assert!(String::from_utf8_lossy(&ok.body).contains("<svg"));
    assert!(ok
        .headers
        .iter()
        .any(|(k, v)| k == "Cache-Control" && v.contains("max-age=31536000")));
    assert_eq!(app.route(&get("/static/flags/zz.svg")).status, 404);
    assert_eq!(app.route(&get("/static/flags/..%2f.svg")).status, 404);
}

#[test]
fn the_settings_page_keeps_the_native_country_select() {
    let app = app();
    let (cookie, _) = register_and_login(&app, "flagger", "correcthorse");
    let mut r = get("/account/settings");
    r.cookie = cookie;
    let page = String::from_utf8(app.route(&r).body).unwrap();
    assert!(page.contains("<select name=\"country\">"));
    assert!(page.contains("data-picker"));
}

#[test]
fn the_tidy_pass_turns_an_empty_table_into_an_empty_state_and_new_into_a_button() {
    let out = crate::web::ui::tidy(
        "<div class=\"card\"><h2>Things</h2><table><tr><th>A</th></tr></table>\
         <a href=\"/x/edit\">New</a><form><button type=\"submit\">Delete</button></form></div>",
        "Things",
    );
    assert!(out.contains("class=\"empty\""), "{out}");
    assert!(!out.contains("<h2>Things</h2>"), "{out}");
    assert!(
        out.contains("class=\"btn btn-primary\" href=\"/x/edit\""),
        "{out}"
    );
    assert!(out.contains("btn btn-danger"), "{out}");
}

#[test]
fn every_page_links_the_site_icon_and_both_icon_paths_answer() {
    let app = app();
    for path in ["/login", "/register", "/credits"] {
        let page = String::from_utf8(app.route(&get(path)).body).unwrap();
        assert!(
            page.contains("<link rel=\"icon\" type=\"image/svg+xml\" href=\"/favicon.svg\">"),
            "{path}"
        );
    }
    let svg = app.route(&get("/favicon.svg"));
    assert_eq!((svg.status, svg.content_type), (200, "image/svg+xml"));
    assert!(String::from_utf8(svg.body)
        .unwrap()
        .contains("<title>RevoServer</title>"));
    let ico = app.route(&get("/favicon.ico"));
    assert_eq!(ico.status, 301);
    assert!(ico
        .headers
        .iter()
        .any(|(k, v)| k == "Location" && v == "/favicon.svg"));
}
