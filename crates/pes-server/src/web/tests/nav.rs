//! The panel's navigation: who sees what, no duplicates, no dead links.

use super::*;
use crate::web::nav::ADMIN_GROUPS;

fn body_of(app: &WebApp, path: &str, cookie: &str) -> (u16, String) {
    let mut r = get(path);
    r.cookie = cookie.to_string();
    let response = app.route(&r);
    (
        response.status,
        String::from_utf8_lossy(&response.body).into_owned(),
    )
}

/// The inner HTML of every element of `class`, as `(label, href)` pairs of
/// the anchors inside the first `<nav ...>` that carries it.
fn links_in(html: &str, nav_marker: &str) -> Vec<(String, String)> {
    let Some(start) = html.find(nav_marker) else {
        return Vec::new();
    };
    let rest = &html[start..];
    let end = rest.find("</nav>").unwrap_or(rest.len());
    let mut out = Vec::new();
    let mut s = &rest[..end];
    while let Some(i) = s.find("<a ") {
        s = &s[i..];
        let href = s
            .split("href=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let inner = s.split_once('>').unwrap().1.split("</a>").next().unwrap();
        let mut label = String::new();
        let mut in_tag = false;
        for c in inner.chars() {
            match c {
                '<' => in_tag = true,
                '>' => in_tag = false,
                c if !in_tag => label.push(c),
                _ => {}
            }
        }
        out.push((label, href.to_string()));
        s = &s[3..];
    }
    out
}

fn top(html: &str) -> Vec<(String, String)> {
    links_in(html, "<nav class=\"primary\"")
}

fn no_duplicates(links: &[(String, String)]) {
    let mut labels: Vec<_> = links.iter().map(|(l, _)| l.clone()).collect();
    labels.sort();
    let n = labels.len();
    labels.dedup();
    assert_eq!(n, labels.len(), "{links:?}");
}

#[test]
fn a_player_nav_has_no_admin_links() {
    let (app, _) = admin_app_with_storage();
    let (cookie, _) = register_and_login(&app, "player", "playerpass1");
    let (status, html) = body_of(&app, "/dashboard", &cookie);
    assert_eq!(status, 200);
    let links = top(&html);
    assert!(links.len() <= 5, "{links:?}");
    assert!(
        links.iter().all(|(_, h)| !h.starts_with("/admin")),
        "{links:?}"
    );
    assert!(!links.iter().any(|(l, _)| l == "Admin"));
    assert!(html.contains("Log Out"));
    no_duplicates(&links);
}

#[test]
fn an_admin_nav_has_exactly_one_admin_entry() {
    let (app, cookie) = admin_app_with_storage();
    let (_, html) = body_of(&app, "/dashboard", &cookie);
    let links = top(&html);
    assert_eq!(
        links.iter().filter(|(l, _)| l == "Admin").count(),
        1,
        "{links:?}"
    );
    assert_eq!(
        links
            .iter()
            .filter(|(_, h)| h.starts_with("/admin"))
            .count(),
        1
    );
    no_duplicates(&links);
}

#[test]
fn the_admin_landing_links_every_admin_route() {
    let (app, cookie) = admin_app_with_storage();
    let (status, html) = body_of(&app, "/admin", &cookie);
    assert_eq!(status, 200);
    // Every parameterless GET route under /admin in the router.
    let source = include_str!("../../web.rs");
    let mut routes: Vec<&str> = source
        .split("(\"GET\", \"/admin")
        .skip(1)
        .map(|r| r.split('"').next().unwrap())
        // `/pes6-cups` only redirects to the in-game section of `/cups`.
        .filter(|r| !r.is_empty() && !r.ends_with("/edit") && *r != "/pes6-cups")
        .collect();
    routes.sort();
    routes.dedup();
    assert!(routes.len() > 15, "{routes:?}");
    for r in routes {
        assert!(
            html.contains(&format!("href=\"/admin{r}\"")),
            "the landing page has no link to /admin{r}"
        );
    }
}

#[test]
fn no_nav_repeats_a_label() {
    let labels: Vec<&str> = ADMIN_GROUPS
        .iter()
        .flat_map(|g| g.items.iter().map(|i| i.label))
        .collect();
    let mut sorted = labels.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(labels.len(), sorted.len());
    let (app, cookie) = admin_app_with_storage();
    for path in ["/admin/audit", "/admin/cups", "/admin/accounts/new"] {
        let (_, html) = body_of(&app, path, &cookie);
        let side = links_in(&html, "<nav class=\"sidenav\"");
        assert!(side.iter().any(|(l, _)| l == "Back to Admin"), "{path}");
        no_duplicates(&side);
        assert!(html.contains("aria-current=\"page\""), "{path}");
    }
}

#[test]
fn every_nav_link_answers_200_for_its_role() {
    let (app, admin) = admin_app_with_storage();
    let (player, _) = register_and_login(&app, "player", "playerpass1");
    let mut seen = std::collections::BTreeSet::new();
    for (cookie, is_admin) in [(&player, false), (&admin, true)] {
        let (_, home) = body_of(&app, "/dashboard", cookie);
        let mut hrefs: Vec<String> = top(&home).into_iter().map(|(_, h)| h).collect();
        for h in hrefs.clone() {
            let (_, page) = body_of(&app, &h, cookie);
            hrefs.extend(
                links_in(&page, "<div class=\"subnav\"")
                    .into_iter()
                    .map(|(_, h)| h),
            );
        }
        if is_admin {
            for g in ADMIN_GROUPS {
                hrefs.extend(g.items.iter().map(|i| i.href.to_string()));
            }
        }
        for h in hrefs {
            let path = h.split('#').next().unwrap().to_string();
            if !seen.insert((is_admin, path.clone())) {
                continue;
            }
            let (status, _) = body_of(&app, &path, cookie);
            assert_eq!(status, 200, "{path} for admin={is_admin}");
        }
    }
}

#[test]
fn a_player_is_refused_the_admin_landing() {
    let (app, _) = admin_app_with_storage();
    let (player, _) = register_and_login(&app, "player", "playerpass1");
    assert_eq!(body_of(&app, "/admin", &player).0, 403);
}

#[test]
fn the_club_title_filter_is_a_component_and_not_a_run_of_links() {
    let (app, cookie) = admin_app_with_storage();
    for path in ["/club", "/admin/clubs"] {
        let (status, html) = body_of(&app, path, &cookie);
        if status != 200 {
            continue;
        }
        if let Some(i) = html.find("class=\"filter\"") {
            assert!(html[i..].contains("<select name=\"title\">"), "{path}");
            assert!(
                html.contains("PES 2011") && !html.contains("Pro Evolution Soccer 2017"),
                "{path}"
            );
        }
        assert!(!html.contains("</a> <a href=\"/club?title="), "{path}");
    }
}

#[test]
fn title_labels_are_short_and_distinct() {
    use crate::web::ui::short_title;
    use pes_proto::Title;
    assert_eq!(short_title(Title::We9Le), "WE9 LE");
    assert_eq!(short_title(Title::We2007), "WE 2007");
    assert_eq!(short_title(Title::Pes2017), "PES 2017");
    assert_eq!(crate::web::ui::pool_label("pes5"), "PES 5 / WE9");
}

#[test]
fn the_filter_components_render_a_select_or_pills() {
    use crate::web::ui;
    let opts = vec![
        (String::new(), "All".to_string()),
        ("a".to_string(), "A".to_string()),
    ];
    assert!(ui::filter_select("/x", "t", "Game", &opts, Some("a"))
        .contains("<option value=\"a\" selected>"));
    let seg = ui::segmented("/x", "t", &opts, None);
    assert!(seg.contains("class=\"filter seg\"") && seg.contains("class=\"on\""));
}
