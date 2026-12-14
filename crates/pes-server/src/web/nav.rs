//! The panel's navigation: one place that says which pages exist, who sees
//! them and how they group. Child module of `web`.
//!
//! Players get a short top bar (Home, Play, Community, Account) with the
//! pages of the current section in a strip beneath it. An administrator gets
//! one more top-bar item, "Admin"; the pages behind it are grouped on the
//! `/admin` landing page and shown as a sidebar on each admin page. The data
//! below is the single source for the top bar, the strips, the sidebar and
//! the landing cards, so a page cannot be in one and missing from another.

use super::{esc, ui::icon, Session};
use pes_service_gate::http::HttpResponse;

/// What the nav needs to know about the request and the deployment. Set on
/// every request, so it is never stale.
#[derive(Clone, Default)]
pub(crate) struct Ctx {
    /// The request path, to highlight the current section.
    pub(crate) path: String,
    /// Whether the public stats pages are served (`[web] public_stats`).
    pub(crate) public: bool,
}

thread_local! {
    /// The path of the request being answered on this thread, for the public
    /// pages, which have no session to carry it. The router is synchronous,
    /// so a request is answered start to finish on one thread.
    static PATH: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

thread_local! {
    /// The deployment's name and brand font for the page being rendered,
    /// set per request beside the path.
    static BRAND: std::cell::RefCell<(String, String, String, String)> = const { std::cell::RefCell::new((String::new(), String::new(), String::new(), String::new())) };
}

thread_local! {
    /// Titles the configuration turned off (`enabled = false`), for the page
    /// being rendered, set per request beside the path.
    static HIDDEN: std::cell::RefCell<Vec<pes_proto::Title>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) fn set_hidden(titles: &[pes_proto::Title]) {
    HIDDEN.with(|h| *h.borrow_mut() = titles.to_vec());
}

pub(crate) fn hidden() -> Vec<pes_proto::Title> {
    HIDDEN.with(|h| h.borrow().clone())
}

pub(crate) fn set_brand(name: &str, font_css: &str, font_family: &str, font_credit: &str) {
    BRAND.with(|b| {
        *b.borrow_mut() = (
            name.to_string(),
            font_css.to_string(),
            font_family.to_string(),
            font_credit.to_string(),
        )
    });
}

/// The configured `server_name`, escaped for HTML.
pub(crate) fn brand_name() -> String {
    let n = BRAND.with(|b| b.borrow().0.clone());
    esc(if n.is_empty() { "RevoServer" } else { &n })
}

/// The default `[web] brand_font_css`: Quick Express as CDNFonts serves it (its family there is `QuickExpress`).
pub(crate) const DEFAULT_BRAND_FONT_CSS: &str = "https://fonts.cdnfonts.com/css/quickexpress";

/// The credit shown for the default font. **Chosen**: the author's readme
/// calls the font freeware, so the credit names the author and the CDN.
pub(crate) const DEFAULT_BRAND_FONT_CREDIT: &str =
    "Brand font: Quick Express by Gray Graphics (freeware), served by CDNFonts";

/// The credit text for the configured font: the operator's own, else the
/// default one when the default stylesheet is in use, else none.
pub(crate) fn brand_font_credit() -> String {
    let (_, css, _, credit) = BRAND.with(|b| b.borrow().clone());
    if css.is_empty() {
        String::new()
    } else if !credit.trim().is_empty() {
        credit.trim().to_string()
    } else if css == DEFAULT_BRAND_FONT_CSS {
        DEFAULT_BRAND_FONT_CREDIT.to_string()
    } else {
        String::new()
    }
}

/// Head markup for the brand font: the credit comment and stylesheet link
/// (only when configured) and the rule that applies it. With the font set
/// the brand is drawn at the face's own weight and style with synthesis
/// off; the bold italic system look applies only while the face is absent.
pub(crate) fn brand_head() -> String {
    format!("{FAVICON_LINK}{}", brand_font_head())
}

/// The site icon, the letter R of the brand (`favicon.svg` beside this file).
const FAVICON: &str = include_str!("favicon.svg");
const FAVICON_LINK: &str = "<link rel=\"icon\" type=\"image/svg+xml\" href=\"/favicon.svg\">";

/// `/favicon.svg`, and `/favicon.ico` sent there: a browser asks for the
/// second on a page without the link (a raw error page, a plain-text reply).
pub(crate) fn favicon(path: &str) -> HttpResponse {
    if path == "/favicon.ico" {
        return HttpResponse {
            status: 301,
            content_type: "text/plain; charset=utf-8",
            body: Vec::new(),
            headers: Vec::new(),
        }
        .with_header("Location", "/favicon.svg");
    }
    HttpResponse {
        status: 200,
        content_type: "image/svg+xml",
        body: FAVICON.as_bytes().to_vec(),
        headers: Vec::new(),
    }
    .with_header("Cache-Control", "public, max-age=86400")
}

fn brand_font_head() -> String {
    let (_, css, family, _) = BRAND.with(|b| b.borrow().clone());
    let credit = brand_font_credit();
    let comment = if credit.is_empty() {
        String::new()
    } else {
        format!("<!-- {} -->", credit.replace("--", "-"))
    };
    let link = if css.is_empty() {
        String::new()
    } else {
        format!("{comment}<link rel=\"stylesheet\" href=\"{}\">", esc(&css))
    };
    let fam = family.replace(['"', '<', '>', '\\'], "");
    let fallback = "\"Arial Black\", Impact, system-ui, sans-serif";
    if css.is_empty() || fam.is_empty() {
        return format!("{link}<style>.brand-name {{ font-family: {fallback}; font-style: italic; font-weight: 800; letter-spacing: 0.01em; }}</style>");
    }
    // The name stays hidden (`brand-wait`) until the face has loaded, so it
    // never shows in the fallback face first. Only a face that fails, or is
    // still missing after the wait, shows the fallback look. Already cached
    // (any page after the first), `check` is true and nothing is hidden.
    let preconnect = url_origin(&css)
        .map(|o| format!("<link rel=\"preconnect\" href=\"{}\" crossorigin>", esc(&o)))
        .unwrap_or_default();
    format!(
        "{preconnect}{link}<style>.brand-name {{ font-family: \"{fam}\", {fallback}; font-weight: normal; font-style: normal; font-synthesis: none; letter-spacing: 0.01em; }} \
         .brand-wait .brand-name {{ visibility: hidden; }} \
         .brand-fallback .brand-name {{ font-style: italic; font-weight: 800; }}</style>\
         <script>(function(){{var d=document.documentElement,q=\"1em \\\"{fam}\\\"\";\
         try{{if(document.fonts.check(q))return;}}catch(e){{return;}}\
         d.classList.add(\"brand-wait\");\
         function done(ok){{if(!d.classList.contains(\"brand-wait\"))return;d.classList.remove(\"brand-wait\");if(!ok)d.classList.add(\"brand-fallback\");}}\
         setTimeout(function(){{done(false)}},{BRAND_FONT_WAIT_MS});\
         document.fonts.load(q).then(function(f){{done(f.length>0)}},function(){{done(false)}});}})();</script>"
    )
}

/// Longest the brand name waits hidden for its face. **Chosen**: the
/// browsers' own block period for a face with no `font-display` is about
/// three seconds.
const BRAND_FONT_WAIT_MS: u32 = 3000;

/// `scheme://host[:port]` of an absolute http(s) URL.
fn url_origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme != "https" && scheme != "http" {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// The header's brand: a mark and the name.
pub(crate) fn brand_link() -> String {
    format!("<a class=\"brand\" href=\"/\"><span class=\"mark\">{}</span><span class=\"brand-name\">{}</span></a>", icon("futbol"), brand_name())
}

pub(crate) fn set_path(path: &str) {
    PATH.with(|p| *p.borrow_mut() = path.to_string());
}

fn current_path() -> String {
    PATH.with(|p| p.borrow().clone())
}

pub(crate) struct Entry {
    pub(crate) label: &'static str,
    pub(crate) href: &'static str,
    /// One line for the admin landing card.
    pub(crate) blurb: &'static str,
}

const fn e(label: &'static str, href: &'static str, blurb: &'static str) -> Entry {
    Entry { label, href, blurb }
}

pub(crate) struct Group {
    pub(crate) label: &'static str,
    pub(crate) items: &'static [Entry],
}

/// Every admin page with a link. Labels say "Manage" where a player-facing
/// page of the same name exists.
pub(crate) const ADMIN_GROUPS: &[Group] = &[
    Group {
        label: "Players",
        items: &[
            e("Accounts", "/admin#accounts", "Search and open accounts"),
            e(
                "Create Account",
                "/admin/accounts/new",
                "Make an account directly",
            ),
            e("Invites", "/admin/invites", "Invite codes for registration"),
            e("Logins", "/admin/logins", "Recent sign-ins"),
            e("IP Bans", "/admin/ipbans", "Blocked addresses"),
        ],
    },
    Group {
        label: "Competitions",
        items: &[
            e(
                "Cups",
                "/admin/cups",
                "Cups for PES 5, WE9, PES 6 and WE 2007",
            ),
            e(
                "Events",
                "/admin/events",
                "myClub events (PES 2016 to PES 2021), leagues, Matchdays and online cups",
            ),
            e(
                "Divisions",
                "/admin/divisions",
                "Divisions and seasons; every game with ranking except PES 4 and PES 2014",
            ),
            e(
                "Manage Groups",
                "/admin/groups",
                "Groups, communities and clans: PES 6, PES 2011 to 2013, PES 2018 to 2021",
            ),
            e(
                "Manage Clubs",
                "/admin/clubs",
                "Master League and myClub clubs: PES 2011 to PES 2021",
            ),
            e(
                "myClub",
                "/admin/myclub",
                "myClub settings: PES 2015 to PES 2021",
            ),
        ],
    },
    Group {
        label: "Moderation",
        items: &[
            e("Rooms", "/admin/rooms", "Rooms open right now"),
            e("Matches", "/admin/matches", "Matches in play and played"),
            e("Chat Log", "/admin/chat", "Search lobby and room chat"),
            e("Reports", "/admin/reports", "Problems players reported"),
            e(
                "Competition Reports",
                "/admin/competition-reports",
                "Disputed results in competitions: PES 5, WE9, PES 6, WE 2007",
            ),
            e("Client Errors", "/admin/errors", "Errors clients sent in"),
        ],
    },
    Group {
        label: "Site",
        items: &[
            e(
                "Announcements",
                "/admin/announcements",
                "Banners on the public pages",
            ),
            e("Site Pages", "/admin/site", "Rules, FAQ and support text"),
            e("Server", "/admin/server", "Server state and controls"),
            e("Lobbies", "/admin/lobbies", "Lobbies per title"),
            e(
                "Configuration",
                "/admin/config",
                "Download the running configuration, secrets redacted",
            ),
        ],
    },
    Group {
        label: "Logs",
        items: &[e("Audit Log", "/admin/audit", "Who changed what")],
    },
];

/// The path part of an href.
fn path_of(href: &str) -> &str {
    href.split('#').next().unwrap_or(href)
}

/// Whether `path` is `href` or below it.
fn under(path: &str, href: &str) -> bool {
    let href = path_of(href);
    path == href || path.strip_prefix(href).is_some_and(|r| r.starts_with('/'))
}

/// The admin group a path belongs to. `/admin/accounts/<id>` has no entry of
/// its own and belongs with account creation.
pub(crate) fn admin_group_for(path: &str) -> Option<&'static Group> {
    if under(path, "/admin/accounts") {
        return ADMIN_GROUPS.first();
    }
    ADMIN_GROUPS.iter().find(|g| {
        g.items
            .iter()
            .any(|i| path_of(i.href) != "/admin" && under(path, i.href))
    })
}

struct Section {
    label: &'static str,
    /// Where the top-bar item goes.
    href: &'static str,
    items: Vec<(&'static str, &'static str)>,
}

fn player_sections(ctx: &Ctx) -> Vec<Section> {
    let mut sections = vec![Section {
        label: "Home",
        href: "/dashboard",
        items: Vec::new(),
    }];
    let mut play = vec![("Get Playing", "/play")];
    if ctx.public {
        play.push(("Live", "/live"));
        play.push(("Matches", "/matches"));
    }
    sections.push(Section {
        label: "Play",
        href: "/play",
        items: play,
    });
    let mut community = vec![
        ("Friends", "/friends"),
        ("Groups", "/groups"),
        ("Clubs", "/club"),
    ];
    if ctx.public {
        community.push(("Leaderboard", "/leaderboard"));
    }
    sections.push(Section {
        label: "Community",
        href: "/friends",
        items: community,
    });
    sections.push(Section {
        label: "Account",
        href: "/account",
        items: vec![
            ("Setup", "/account"),
            ("Settings", "/account/settings"),
            ("Report a Problem", "/account/report"),
        ],
    });
    sections
}

/// Whether a section is the current one: any of its pages, or its own
/// top-bar target, is the path or a parent of it.
fn section_is_current(s: &Section, path: &str) -> bool {
    under(path, s.href)
        || (s.label == "Play" && under(path, "/pes4"))
        || s.items.iter().any(|(_, h)| under(path, h))
}

/// The icon for a nav label or admin entry. **Chosen.** Unlisted labels get none.
pub(crate) fn icon_for(label: &str) -> &'static str {
    match label {
        "Home" | "Dashboard" => "house",
        "Play" | "Live" | "Get Playing" => "gamepad",
        "Matches" | "PES 4 Matches" => "futbol",
        "Community" | "Friends" => "users",
        "Groups" | "Manage Groups" => "people-group",
        "Clubs" | "Manage Clubs" => "shield-halved",
        "Leaderboard" | "Rankings" | "Champions" | "Standings" => "trophy",
        "Account" | "Accounts" => "user",
        "Setup" => "list-check",
        "Settings" | "Configuration" => "gear",
        "Report a Problem" | "Reports" | "Competition Reports" => "flag",
        "Admin" => "shield-halved",
        "Create Account" => "user-plus",
        "Invites" => "envelope",
        "Logins" => "right-to-bracket",
        "IP Bans" => "ban",
        "Cups" | "Competitions" => "trophy",
        "Events" => "calendar",
        "Divisions" => "chart-line",
        "myClub" => "star",
        "Rooms" => "door-open",
        "Chat Log" => "comments",
        "Client Errors" => "triangle-exclamation",
        "Announcements" => "bullhorn",
        "Site Pages" | "Rules" | "FAQ" | "Support" | "Info" => "file-lines",
        "Server" => "server",
        "Lobbies" => "clipboard-list",
        "Audit Log" => "scroll",
        _ => "",
    }
}

fn link(label: &str, href: &str, current: bool) -> String {
    let ic = icon(icon_for(label));
    if current {
        format!(
            "<a href=\"{href}\" class=\"on\" aria-current=\"page\">{ic}{}</a>",
            esc(label)
        )
    } else {
        format!("<a href=\"{href}\">{ic}{}</a>", esc(label))
    }
}

/// The items of the section holding `path`, highlighting the deepest match
/// (so `/account/settings` lights Settings and not Setup).
fn best_item<'a>(items: &'a [(&'a str, &'a str)], path: &str) -> Option<&'a str> {
    items
        .iter()
        .filter(|(_, h)| under(path, h))
        .max_by_key(|(_, h)| h.len())
        .map(|(_, h)| *h)
}

/// The top bar, including the log out button, for a signed-in session.
pub(crate) fn top_bar(session: &Session, ctx: &Ctx) -> String {
    let path = ctx.path.as_str();
    let mut out = String::from(
        "<input type=\"checkbox\" id=\"navtoggle\" class=\"navtoggle\" aria-label=\"Menu\">\
         <label for=\"navtoggle\" class=\"burger\">{}Menu</label><nav class=\"primary\" aria-label=\"Main\">",
    );
    out = out.replacen("{}", &icon("bars"), 1);
    for s in player_sections(ctx) {
        out.push_str(&link(s.label, s.href, section_is_current(&s, path)));
    }
    if session.admin {
        out.push_str(&link("Admin", "/admin", under(path, "/admin")));
    }
    out.push_str(&format!(
        "<form method=\"post\" action=\"/logout\" class=\"usermenu\">\
         <input type=\"hidden\" name=\"csrf\" value=\"{}\">\
         <button type=\"submit\" class=\"link\">{}Log Out</button></form></nav>",
        esc(session.csrf()),
        icon("right-from-bracket")
    ));
    out
}

/// The strip under the top bar listing the current player section's pages;
/// empty outside a section that has several, and on admin pages.
pub(crate) fn section_strip(session: &Session, ctx: &Ctx) -> String {
    let path = ctx.path.as_str();
    if session.account.is_none() || under(path, "/admin") {
        return String::new();
    }
    let Some(s) = player_sections(ctx)
        .into_iter()
        .find(|s| section_is_current(s, path))
    else {
        return String::new();
    };
    if s.items.len() < 2 {
        return String::new();
    }
    let on = best_item(&s.items, path);
    let links: String = s
        .items
        .iter()
        .map(|(l, h)| link(l, h, on == Some(*h)))
        .collect();
    format!(
        "<div class=\"subnav\"><nav class=\"subnav-inner\" aria-label=\"{}\">{links}</nav></div>",
        s.label
    )
}

/// The sidebar of an admin sub-page: a way back and the pages of its group.
/// `None` on the landing page and outside the admin area.
pub(crate) fn admin_sidebar(session: &Session, ctx: &Ctx) -> Option<String> {
    let path = ctx.path.as_str();
    if !session.admin || path == "/admin" || !under(path, "/admin") {
        return None;
    }
    let group = admin_group_for(path)?;
    let on = group
        .items
        .iter()
        .filter(|i| under(path, i.href))
        .max_by_key(|i| path_of(i.href).len())
        .map(|i| i.href);
    let links: String = group
        .items
        .iter()
        .map(|i| link(i.label, i.href, on == Some(i.href)))
        .collect();
    Some(format!(
        "<nav class=\"sidenav\" aria-label=\"Admin\">\
         <input type=\"checkbox\" id=\"sidetoggle\" class=\"navtoggle\" aria-label=\"{g} menu\">\
         <label for=\"sidetoggle\" class=\"burger\">{g}</label>\
         <div class=\"sidelist\"><a href=\"/admin\" class=\"back\">{back}Back to Admin</a>\
         <h3>{g}</h3>{links}</div></nav>",
        g = group.label,
        back = icon("arrow-left"),
    ))
}

fn group_icon(label: &str) -> &'static str {
    match label {
        "Players" => "users",
        "Competitions" => "trophy",
        "Moderation" => "shield-halved",
        "Site" => "server",
        _ => "scroll",
    }
}

/// The cards of the admin landing page, one per group.
pub(crate) fn admin_cards() -> String {
    let cards: String = ADMIN_GROUPS
        .iter()
        .map(|g| {
            let items: String = g
                .items
                .iter()
                .map(|i| {
                    format!(
                        "<li><a href=\"{}\">{}<span class=\"navtxt\"><b>{}</b><span class=\"muted\">{}</span></span></a></li>",
                        i.href,
                        icon(icon_for(i.label)),
                        esc(i.label),
                        esc(&super::ui::without_hidden(i.blurb))
                    )
                })
                .collect();
            format!(
                "<div class=\"card\"><h2>{}{}</h2><ul class=\"navlist\">{items}</ul></div>",
                icon(group_icon(g.label)),
                g.label
            )
        })
        .collect();
    format!("<div class=\"card-grid\">{cards}</div>")
}

pub(crate) const CSS: &str = "
.navtoggle { position: absolute; opacity: 0; pointer-events: none; }
.burger { display: none; align-items: center; gap: 0.5rem; color: var(--header-text); font-size: 0.95rem; cursor: pointer; min-height: var(--tap);
          border: 1px solid rgba(255,255,255,0.18); border-radius: 0.5rem; padding: 0 0.9rem; }
header nav.primary { flex: 1; justify-content: flex-start; margin-left: 1rem; }
header nav.primary a.on { color: white; background: rgba(255,255,255,0.1); box-shadow: inset 0 -2px 0 var(--accent); }
header nav.primary .usermenu { margin-left: auto; }
.subnav { background: var(--surface); border-bottom: 1px solid var(--border); }
.subnav-inner { max-width: 90rem; margin: 0 auto; padding: 0 1.5rem; display: flex; flex-wrap: wrap; gap: 0 0.5rem; }
.subnav-inner a, .sidenav a { color: var(--muted); text-decoration: none; font-size: 0.95rem; line-height: 1; display: flex; align-items: center; gap: 0.55rem; }
.subnav-inner a { border-top: 2px solid transparent; }
.subnav-inner a { min-height: var(--tap); padding: 0 0.85rem; border-bottom: 2px solid transparent; }
.subnav-inner a:hover { color: var(--text); text-decoration: none; }
.subnav-inner a.on, .sidenav a.on { color: var(--text); font-weight: 600; }
.subnav-inner a.on { border-bottom-color: var(--accent); }
.admin-layout { max-width: 90rem; margin: 2rem auto 4rem; padding: 0 1.5rem;
                display: grid; grid-template-columns: 15rem minmax(0, 1fr); gap: 2rem; align-items: start; }
.admin-layout main { margin: 0; padding: 0; max-width: none; overflow-x: auto; }
.sidenav { position: sticky; top: 5rem; }
.sidenav .sidelist { display: flex; flex-direction: column; gap: 0.2rem; }
.sidenav a { min-height: var(--tap); padding: 0 0.85rem; border-radius: 0.5rem; }
.sidenav a:hover { background: var(--code-bg); text-decoration: none; color: var(--text); }
.sidenav a.on { background: var(--code-bg); box-shadow: inset 3px 0 0 var(--accent); }
.sidenav a.back { color: var(--accent); margin-bottom: 0.75rem; }
.sidenav h3 { margin: 0.5rem 0.85rem; color: var(--muted); font-size: 0.75rem; text-transform: uppercase; letter-spacing: 0.06em; }
.sidenav .burger { color: var(--text); border-color: var(--border); }
.navlist { list-style: none; margin: 0; padding: 0; }
.navlist li { border-top: 1px solid var(--border); }
.navlist li:first-child { border-top: none; }
.navlist a, .navlist a:visited { display: flex; align-items: center; gap: 0.85rem; min-height: 3.25rem; padding: 0.5rem 0.5rem; margin: 0 -0.5rem; border-radius: 0.5rem; color: var(--text); text-decoration: none; }
.navlist a:hover { background: var(--code-bg); text-decoration: none; }
.navlist a .ic { font-size: 1.1rem; color: var(--accent); width: 1.5rem; }
.navtxt { display: flex; flex-direction: column; line-height: 1.3; }
.navtxt b { font-weight: 600; }
.navtxt .muted { font-size: 0.82rem; }
@media (max-width: 56rem) {
  .admin-layout { display: block; padding: 0 1rem; margin-top: 1.25rem; }
  .sidenav { position: static; margin-bottom: 1.25rem; }
  .sidenav .burger { display: flex; margin: 0; background: var(--surface); }
  .sidenav .sidelist { display: none; margin-top: 0.5rem; }
  .sidenav .navtoggle:checked ~ .sidelist { display: flex; }
}
@media (max-width: 48rem) {
  .burger { display: inline-flex; margin: 0 0 0 auto; align-self: center; }
  header { position: sticky; }
  header nav.primary { display: none; flex: none; width: 100%; flex-direction: column; align-items: stretch; gap: 0.25rem; margin: 0; padding: 0.5rem 0 1rem; }
  header .navtoggle:checked ~ nav.primary { display: flex; animation: slide 0.18s ease-out; }
  header nav.primary a, header nav.primary .link { width: 100%; }
  header nav.primary .usermenu { margin-left: 0; }
  .subnav-inner { padding: 0 0.5rem; overflow-x: auto; flex-wrap: nowrap; }
  .subnav-inner a { white-space: nowrap; }
}
@keyframes slide { from { opacity: 0; transform: translateY(-0.5rem); } to { opacity: 1; transform: none; } }
";

/// The public pages' sections. Same shape as the player sections: a top-bar
/// item per section, the section's pages in the strip beneath.
fn public_sections() -> Vec<Section> {
    vec![
        Section {
            label: "Home",
            href: "/",
            items: Vec::new(),
        },
        Section {
            label: "Play",
            href: "/live",
            items: vec![("Live", "/live"), ("Matches", "/matches")],
        },
        Section {
            label: "Rankings",
            href: "/leaderboard",
            items: vec![
                ("Leaderboard", "/leaderboard"),
                ("Standings", "/standings"),
                ("Champions", "/champions"),
            ],
        },
        Section {
            label: "Competitions",
            href: "/competitions",
            items: vec![("Competitions", "/competitions"), ("Events", "/events")],
        },
        Section {
            label: "Info",
            href: "/rules",
            items: vec![
                ("Rules", "/rules"),
                ("FAQ", "/faq"),
                ("Support", "/support"),
                ("Credits", "/credits"),
            ],
        },
    ]
}

/// The top bar and section strip of a public page. `extra` is the
/// operator's own menu links, already HTML.
pub(crate) fn public_chrome(extra: &str) -> (String, String) {
    let path = current_path();
    let sections = public_sections();
    let mut bar = String::from(
        "<input type=\"checkbox\" id=\"navtoggle\" class=\"navtoggle\" aria-label=\"Menu\">\
         <label for=\"navtoggle\" class=\"burger\">Menu</label><nav class=\"primary\" aria-label=\"Main\">",
    );
    for s in &sections {
        let on = if s.href == "/" {
            path == "/"
        } else {
            section_is_current(s, &path)
        };
        bar.push_str(&link(s.label, s.href, on));
    }
    bar.push_str(extra);
    bar.push_str(&format!(
        "<span class=\"usermenu\">{}</span></nav>",
        link("Account", "/account", under(&path, "/account"))
    ));
    let strip = sections
        .iter()
        .find(|s| s.href != "/" && section_is_current(s, &path))
        .filter(|s| s.items.len() > 1)
        .map(|s| {
            let on = best_item(&s.items, &path);
            let links: String = s.items.iter().map(|(l, h)| link(l, h, on == Some(*h))).collect();
            format!(
                "<div class=\"subnav\"><nav class=\"subnav-inner\" aria-label=\"{}\">{links}</nav></div>",
                s.label
            )
        })
        .unwrap_or_default();
    (bar, strip)
}
