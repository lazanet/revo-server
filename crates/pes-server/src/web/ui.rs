//! The panel's design system: one stylesheet of tokens and component rules,
//! and server-side helpers that emit the markup those rules style. Every
//! page, panel and public, builds from these so spacing, color and states
//! stay the same everywhere. Child module of `web`.
//!
//! Helpers (all return HTML `String`s; text arguments are escaped, `body`
//! arguments are trusted HTML):
//!
//! - [`short_title`], [`pool_label`]: the one title label used everywhere
//!   ("PES 5", "WE9", "WE9 LE", "PES 6", "WE 2007", "PES 2008" ... "PES 2021").
//! - [`card`]`("Title", body)`: a titled surface.
//! - [`button`]`("Save", Kind::Primary)`: a submit button;
//!   [`button_link`]`("Open", "/x", Kind::Secondary)`: a link styled as one.
//!   Kinds: `Primary`, `Secondary`, `Danger`.
//! - [`badge`]`("Banned", Tone::Bad)`. Tones: `Neutral`, `Good`, `Warn`, `Bad`.
//! - [`table`]`(&["Name", "Rating"], rows)`: zebra rows, and on a phone each
//!   row stacks as a labelled block. Rows are `Vec<Vec<String>>` of cell HTML.
//! - [`field`]`("Name", "name", value, error)`: a labelled text input with an
//!   optional error line. [`field_input`] takes a type.
//! - [`filter_select`]`("/club", "title", "Game", &options, current)`: a GET
//!   form with a select, for long option lists such as titles.
//! - [`games_line`]`("PES 2011 to PES 2021")`: the muted line under the heading
//!   of a page that applies to some games only; [`game_name`] and
//!   [`game_filter`] label and filter a list that mixes games.
//! - [`segmented`]`("/leaderboard", "view", &options, current)`: pill links
//!   for a short list (two to six) of choices.
//! - [`tabs`]`(&[("Label", "/href", is_current)])`: an underlined tab strip.
//! - [`empty_state`]`("Nothing here yet.", Some(("Create one", "/x")))`.
//! - [`pager`]`("/matches", "page", page, has_next)`.
//!
//! - [`icon`]`("house")`: a Font Awesome Free solid icon as inline SVG
//!   (CC BY 4.0, see LICENSES/third-party.md); [`with_icon`] pairs one with a label.
//! - [`page_header`]`("Title", "subtitle", actions_html)`.
//! - [`country_picker`]: a searchable flag picker over a native select.
//!
//! Bare `<a>` runs are not a way to filter: use [`filter_select`] or
//! [`segmented`].

use pes_proto::Title;

use super::esc;
use super::icons::ICONS;

/// The short label for a title. **Chosen**: the retail names are long
/// ("Pro Evolution Soccer 2017") and the lists they appear in are narrow.
pub(crate) fn short_title(t: Title) -> &'static str {
    match t {
        Title::Pes5 => "PES 5",
        Title::We9 => "WE9",
        Title::We9Le => "WE9 LE",
        Title::Pes6 => "PES 6",
        Title::We2007 => "WE 2007",
        Title::Pes2008 => "PES 2008",
        Title::Pes2009 => "PES 2009",
        Title::Pes2010 => "PES 2010",
        Title::Pes2011 => "PES 2011",
        Title::Pes2012 => "PES 2012",
        Title::Pes2013 => "PES 2013",
        Title::Pes2014 => "PES 2014",
        Title::Pes2015 => "PES 2015",
        Title::Pes2016 => "PES 2016",
        Title::Pes2017 => "PES 2017",
        Title::Pes2018 => "PES 2018",
        Title::Pes2019 => "PES 2019",
        Title::Pes2020 => "PES 2020",
        Title::Pes2021 => "PES 2021",
        Title::Mgo2 => "MGO 2",
    }
}

/// A ranking pool's label: a title's short label, or the joint PES 5 / PES 6
/// pools by their joint names.
pub(crate) fn pool_label(pool: &str) -> String {
    match pool {
        "pes5" => without_hidden("PES 5 / WE9"),
        "pes6" => without_hidden("PES 6 / WE 2007"),
        p => Title::from_str(p).map_or_else(|| p.to_string(), |t| short_title(t).to_string()),
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Primary,
    Secondary,
    Danger,
}

impl Kind {
    fn class(self) -> &'static str {
        match self {
            Kind::Primary => "btn btn-primary",
            Kind::Secondary => "btn",
            Kind::Danger => "btn btn-danger",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Tone {
    Neutral,
    Good,
    Warn,
    Bad,
}

/// A Font Awesome solid icon by name, as decorative inline SVG. Empty for an
/// unknown name, so a typo costs an icon and not a page.
pub(crate) fn icon(name: &str) -> String {
    match ICONS.iter().find(|(n, ..)| *n == name) {
        Some((_, vb, d)) => format!(
            "<svg class=\"ic\" viewBox=\"{vb}\" aria-hidden=\"true\" focusable=\"false\"><path fill=\"currentColor\" d=\"{d}\"/></svg>"
        ),
        None => String::new(),
    }
}

/// An icon followed by a label (escaped).
pub(crate) fn with_icon(name: &str, label: &str) -> String {
    format!("{}<span>{}</span>", icon(name), esc(label))
}

/// The icon a button of this label gets, by its first word.
fn icon_for_label(label: &str) -> &'static str {
    let l = label.to_ascii_lowercase();
    let first = l.split_whitespace().next().unwrap_or("");
    match first {
        "save" | "apply" | "update" => "floppy-disk",
        "add" | "create" | "new" | "invite" => "plus",
        "delete" | "remove" | "unlink" | "end" => "trash",
        "download" => "download",
        "link" | "sign" if l.contains("steam") || first == "link" => "link",
        "search" | "show" | "find" => "magnifying-glass",
        "ban" | "kick" | "mute" | "close" => "ban",
        "resend" | "send" | "mail" | "broadcast" => "envelope",
        "confirm" | "approve" | "resolve" => "circle-check",
        "cancel" | "deactivate" => "xmark",
        "copy" => "clipboard-list",
        "log" | "login" => "right-to-bracket",
        "register" => "user-plus",
        "previous" => "arrow-left",
        _ => "",
    }
}

pub(crate) fn button(label: &str, kind: Kind) -> String {
    let ic = icon_for_label(label);
    let icon = if ic.is_empty() {
        String::new()
    } else {
        icon(ic)
    };
    format!(
        "<button type=\"submit\" class=\"{}\">{icon}{}</button>",
        kind.class(),
        esc(label)
    )
}

pub(crate) fn button_link(label: &str, href: &str, kind: Kind) -> String {
    let ic = icon_for_label(label);
    let icon = if ic.is_empty() {
        String::new()
    } else {
        icon(ic)
    };
    format!(
        "<a class=\"{}\" href=\"{}\">{icon}{}</a>",
        kind.class(),
        esc(href),
        esc(label)
    )
}

/// The page's title area: heading, optional one-line subtitle, and actions
/// (trusted HTML, usually buttons) at the right.
pub(crate) fn page_header(title: &str, subtitle: &str, actions: &str) -> String {
    let sub = if subtitle.is_empty() {
        String::new()
    } else {
        format!("<p class=\"lede\">{}</p>", esc(subtitle))
    };
    let act = if actions.is_empty() {
        String::new()
    } else {
        format!("<div class=\"page-actions\">{actions}</div>")
    };
    format!(
        "<div class=\"page-head\"><div><h1>{}</h1>{sub}</div>{act}</div>",
        esc(title)
    )
}

/// The country field: a native select (the real form field, and the whole
/// widget without script) with a searchable flag list layered over it by
/// [`PICKER_SCRIPT`]. `countries` are `(code, name)`.
pub(crate) fn country_picker(countries: &[(&str, &str)], selected: &str) -> String {
    let options: String = countries
        .iter()
        .map(|(code, name)| {
            format!(
                "<option value=\"{code}\"{}>{name}</option>",
                if *code == selected { " selected" } else { "" }
            )
        })
        .collect();
    format!(
        "<span class=\"picker\" data-picker><select name=\"country\"><option value=\"\">Not set</option>{options}</select></span>"
    )
}

/// Wires every `[data-picker]`: hides its select, shows a button with the
/// current flag and name, and opens a filterable list of flag and name rows.
/// Selecting a row sets the select. Arrow keys, Enter and Escape work.
pub(crate) const PICKER_SCRIPT: &str = "
(function () {
  document.querySelectorAll('[data-picker]').forEach(function (box) {
    var sel = box.querySelector('select');
    var opts = Array.prototype.slice.call(sel.options);
    function flag(o) { return o.value ? '<img class=\"flag\" width=\"20\" height=\"15\" alt=\"\" src=\"/static/flags/' + o.value.toLowerCase() + '.svg\"> ' : ''; }
    var btn = document.createElement('button'); btn.type = 'button'; btn.className = 'btn picker-btn';
    btn.setAttribute('aria-haspopup', 'listbox'); btn.setAttribute('aria-expanded', 'false');
    var pop = document.createElement('div'); pop.className = 'picker-pop'; pop.hidden = true;
    var q = document.createElement('input'); q.type = 'search'; q.placeholder = 'Type to filter'; q.setAttribute('aria-label', 'Filter countries');
    var list = document.createElement('ul'); list.setAttribute('role', 'listbox');
    pop.appendChild(q); pop.appendChild(list);
    function label() { var o = sel.options[sel.selectedIndex]; btn.innerHTML = flag(o) + '<span>' + o.text + '</span>'; }
    function fill() {
      var t = q.value.toLowerCase(); list.innerHTML = '';
      opts.forEach(function (o) {
        if (t && o.text.toLowerCase().indexOf(t) < 0) return;
        var li = document.createElement('li'); li.setAttribute('role', 'option'); li.tabIndex = -1;
        li.innerHTML = flag(o) + o.text; li.dataset.v = o.value;
        li.addEventListener('click', function () { choose(o.value); });
        li.addEventListener('keydown', function (e) {
          if (e.key === 'Enter') choose(o.value);
          if (e.key === 'ArrowDown' && li.nextSibling) li.nextSibling.focus();
          if (e.key === 'ArrowUp') (li.previousSibling || q).focus();
        });
        list.appendChild(li);
      });
    }
    function open() { pop.hidden = false; btn.setAttribute('aria-expanded', 'true'); q.value = ''; fill(); q.focus(); }
    function close() { pop.hidden = true; btn.setAttribute('aria-expanded', 'false'); btn.focus(); }
    function choose(v) { sel.value = v; label(); pop.hidden = true; btn.setAttribute('aria-expanded', 'false'); btn.focus(); }
    btn.addEventListener('click', function () { pop.hidden ? open() : close(); });
    q.addEventListener('input', fill);
    q.addEventListener('keydown', function (e) {
      if (e.key === 'ArrowDown' && list.firstChild) { e.preventDefault(); list.firstChild.focus(); }
      if (e.key === 'Enter') { e.preventDefault(); if (list.firstChild) choose(list.firstChild.dataset.v); }
    });
    box.addEventListener('keydown', function (e) { if (e.key === 'Escape' && !pop.hidden) close(); });
    document.addEventListener('click', function (e) { if (!box.contains(e.target)) { pop.hidden = true; btn.setAttribute('aria-expanded', 'false'); } });
    sel.style.display = 'none'; box.appendChild(btn); box.appendChild(pop); label();
  });
})();
";

pub(crate) fn card(title: &str, body: &str) -> String {
    format!("<div class=\"card\"><h2>{}</h2>{body}</div>", esc(title))
}

pub(crate) fn badge(text: &str, tone: Tone) -> String {
    let t = match tone {
        Tone::Neutral => "",
        Tone::Good => " good",
        Tone::Warn => " warn",
        Tone::Bad => " bad",
    };
    format!("<span class=\"badge{t}\">{}</span>", esc(text))
}

/// A table whose rows stack on a phone, each cell carrying its column name.
pub(crate) fn table(headers: &[&str], rows: Vec<Vec<String>>) -> String {
    let head: String = headers
        .iter()
        .map(|h| format!("<th>{}</th>", esc(h)))
        .collect();
    let body: String = rows
        .iter()
        .map(|r| {
            let cells: String = r
                .iter()
                .zip(headers)
                .map(|(c, h)| format!("<td data-label=\"{}\">{c}</td>", esc(h)))
                .collect();
            format!("<tr>{cells}</tr>")
        })
        .collect();
    format!("<table class=\"stack\"><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table>")
}

pub(crate) fn field_input(
    label: &str,
    name: &str,
    kind: &str,
    value: &str,
    error: Option<&str>,
) -> String {
    let err = error
        .map(|e| {
            format!(
                "<span class=\"error\">{}</span>",
                esc(super::sentence(e).as_str())
            )
        })
        .unwrap_or_default();
    format!(
        "<label>{} <input type=\"{kind}\" name=\"{}\" value=\"{}\"></label>{err}",
        esc(label),
        esc(name),
        esc(value)
    )
}

pub(crate) fn field(label: &str, name: &str, value: &str, error: Option<&str>) -> String {
    field_input(label, name, "text", value, error)
}

/// A GET form with a select and a Filter button. `options` are
/// `(value, label)`; an empty value means "all". Hidden in no way: it works
/// without script.
pub(crate) fn filter_select(
    action: &str,
    param: &str,
    label: &str,
    options: &[(String, String)],
    current: Option<&str>,
) -> String {
    filter_select_keeping(action, param, label, options, current, &[])
}

/// [`filter_select`] that also carries other query parameters (a search
/// text, say) as hidden fields, so applying the filter keeps them.
pub(crate) fn filter_select_keeping(
    action: &str,
    param: &str,
    label: &str,
    options: &[(String, String)],
    current: Option<&str>,
    keep: &[(&str, &str)],
) -> String {
    filter_form(action, "", param, label, options, current, keep, "Filter")
}

/// The one filter form: `lead` (extra controls such as a search box, already
/// HTML) then the select and one neutral button. The button carries no
/// icon: a filter does not save anything.
#[allow(clippy::too_many_arguments)]
pub(crate) fn filter_form(
    action: &str,
    lead: &str,
    param: &str,
    label: &str,
    options: &[(String, String)],
    current: Option<&str>,
    keep: &[(&str, &str)],
    button_label: &str,
) -> String {
    let opts: String = options
        .iter()
        .map(|(v, l)| {
            let sel = if Some(v.as_str()) == current || (current.is_none() && v.is_empty()) {
                " selected"
            } else {
                ""
            };
            format!("<option value=\"{}\"{sel}>{}</option>", esc(v), esc(l))
        })
        .collect();
    let hidden: String = keep
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| {
            format!(
                "<input type=\"hidden\" name=\"{}\" value=\"{}\">",
                esc(k),
                esc(v)
            )
        })
        .collect();
    format!(
        "<form method=\"get\" action=\"{}\" class=\"filter\">{lead}<label>{} \
         <select name=\"{}\">{opts}</select></label>{hidden}\
         <button type=\"submit\" class=\"btn\">{}</button></form>",
        esc(action),
        esc(label),
        esc(param),
        esc(button_label)
    )
}

/// The muted line under the heading of a page that applies to some games
/// only. `games` is plain text such as "PES 2011 to PES 2021".
pub(crate) fn games_line(games: &str) -> String {
    format!(
        "<p class=\"lede\">Applies to: {}</p>",
        esc(&without_hidden(games))
    )
}

/// `text` with the names of the titles the configuration turned off taken
/// out of its lists ("PES 5, WE9, PES 6 and WE 2007" is "PES 5 and PES 6"
/// with WE9 and WE2007 off). Only the WE titles are matched: they are the
/// ones named one by one in these lines, while the others appear in ranges.
pub(crate) fn without_hidden(text: &str) -> String {
    let hidden = super::nav::hidden();
    if hidden.is_empty() {
        return text.to_string();
    }
    let mut names: Vec<&str> = Vec::new();
    for t in hidden {
        match t {
            Title::We9Le => names.push("WE9 LE"),
            Title::We9 => names.push("WE9"),
            Title::We2007 => names.extend(["WE 2007", "WE2007"]),
            _ => {}
        }
    }
    // Longer names first, so "WE9 LE" goes before "WE9" can match its start.
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    // A list ending "and X" with X hidden gets its "and" back before the new
    // last item.
    let lost_and = names.iter().any(|n| {
        text.match_indices(&format!(" and {n}")).any(|(at, m)| {
            text[at + m.len()..]
                .chars()
                .next()
                .is_none_or(|c| matches!(c, '.' | ')' | ';'))
        })
    });
    let mut out = text.to_string();
    for name in names {
        out = remove_listed(&out, name);
    }
    if lost_and && !out.contains(" and ") {
        if let Some(at) = out.rfind(", ") {
            out.replace_range(at..at + 2, " and ");
        }
    }
    out
}

/// One name out of a list, with the separator it took: ", X," "X, " ", X and
/// " " and X" " / X" and a trailing ", X". A match must end at a word edge,
/// so "WE9" leaves "WE9 LE" alone.
fn remove_listed(text: &str, name: &str) -> String {
    let edge = |rest: &str| {
        rest.chars()
            .next()
            .is_none_or(|c| !(c.is_alphanumeric() || c == ' ' && rest[1..].starts_with("LE")))
    };
    let mut out = text.to_string();
    loop {
        let before = out.clone();
        for (pat, with) in [
            (format!(", {name},"), ","),
            (format!(", {name} and "), " and "),
            (format!(" and {name}"), ""),
            (format!(" / {name}"), ""),
            (format!(", {name}"), ""),
            (format!("{name}, "), ""),
            (format!("{name} and "), ""),
        ] {
            let Some(at) = out.find(&pat) else { continue };
            let end = at + pat.len();
            let tail_ok = if pat.ends_with(name) {
                edge(&out[end..])
            } else {
                true
            };
            if tail_ok {
                out.replace_range(at..end, with);
                break;
            }
        }
        if out == before {
            break;
        }
    }
    out
}

/// A stored title key ("pes2013") as the panel names the game ("PES 2013").
/// A key that is no title is shown as stored, and "-" when empty.
pub(crate) fn game_name(key: &str) -> String {
    match Title::from_str(key) {
        Some(t) => short_title(t).to_string(),
        None if key.is_empty() => "-".to_string(),
        None => key.to_string(),
    }
}

/// The titles among `keys`, each once, in the order of [`Title::ALL`].
/// Unknown and empty keys are left out: they cannot be chosen in a filter.
pub(crate) fn games_present<'a>(keys: impl IntoIterator<Item = &'a str>) -> Vec<Title> {
    let seen: Vec<Title> = keys.into_iter().filter_map(Title::from_str).collect();
    Title::ALL
        .iter()
        .copied()
        .filter(|t| seen.contains(t))
        .collect()
}

/// The game a query asks for (`title=pes2013`), when it names a title.
pub(crate) fn game_wanted(fields: &std::collections::HashMap<String, String>) -> Option<Title> {
    fields.get("title").and_then(|t| Title::from_str(t.trim()))
}

/// The game filter above a mixed list: a select of the games present plus
/// "All games", sent as `title`. `keep` carries the list's other parameters.
pub(crate) fn game_filter(
    action: &str,
    present: &[Title],
    current: Option<Title>,
    keep: &[(&str, &str)],
) -> String {
    let mut options = vec![(String::new(), "All games".to_string())];
    options.extend(
        present
            .iter()
            .map(|t| (t.as_str().to_string(), short_title(*t).to_string())),
    );
    filter_select_keeping(
        action,
        "title",
        "Game",
        &options,
        current.map(|t| t.as_str()),
        keep,
    )
}

/// [`game_filter`] with a search box in front, on one row: `q` is the search
/// parameter, `placeholder` its hint and `button_label` the one button.
pub(crate) fn game_search_filter(
    action: &str,
    present: &[Title],
    current: Option<Title>,
    q: &str,
    placeholder: &str,
    button_label: &str,
) -> String {
    let mut options = vec![(String::new(), "All games".to_string())];
    options.extend(
        present
            .iter()
            .map(|t| (t.as_str().to_string(), short_title(*t).to_string())),
    );
    let lead = format!(
        "<input type=\"text\" name=\"q\" value=\"{}\" placeholder=\"{}\" aria-label=\"{}\">",
        esc(q),
        esc(placeholder),
        esc(placeholder)
    );
    filter_form(
        action,
        &lead,
        "title",
        "Game",
        &options,
        current.map(|t| t.as_str()),
        &[],
        button_label,
    )
}

/// Pill links for a short list of choices; the current one is marked.
pub(crate) fn segmented(
    base: &str,
    param: &str,
    options: &[(String, String)],
    current: Option<&str>,
) -> String {
    let links: String = options
        .iter()
        .map(|(v, l)| {
            let on = Some(v.as_str()) == current || (current.is_none() && v.is_empty());
            let href = if v.is_empty() {
                base.to_string()
            } else {
                format!("{base}?{param}={}", esc(v))
            };
            if on {
                format!(
                    "<a href=\"{href}\" class=\"on\" aria-current=\"true\">{}</a>",
                    esc(l)
                )
            } else {
                format!("<a href=\"{href}\">{}</a>", esc(l))
            }
        })
        .collect();
    format!("<div class=\"filter seg\" role=\"group\">{links}</div>")
}

pub(crate) fn tabs(items: &[(&str, &str, bool)]) -> String {
    let links: String = items
        .iter()
        .map(|(l, h, on)| {
            let cls = if *on {
                " class=\"on\" aria-current=\"page\""
            } else {
                ""
            };
            format!("<a href=\"{}\"{cls}>{}</a>", esc(h), esc(l))
        })
        .collect();
    format!("<nav class=\"tabs\">{links}</nav>")
}

pub(crate) fn empty_state(text: &str, action: Option<(&str, &str)>) -> String {
    let act = action
        .map(|(l, h)| format!("<p>{}</p>", button_link(l, h, Kind::Primary)))
        .unwrap_or_default();
    format!("<div class=\"empty\"><p>{}</p>{act}</div>", esc(text))
}

pub(crate) fn pager(base: &str, param: &str, page: u32, has_next: bool) -> String {
    let sep = if base.contains('?') { '&' } else { '?' };
    let prev = if page > 1 {
        format!(
            "<a class=\"btn\" href=\"{base}{sep}{param}={}\">Previous</a>",
            page - 1
        )
    } else {
        String::new()
    };
    let next = if has_next {
        format!(
            "<a class=\"btn\" href=\"{base}{sep}{param}={}\">Next</a>",
            page + 1
        )
    } else {
        String::new()
    };
    if prev.is_empty() && next.is_empty() {
        return String::new();
    }
    format!("<div class=\"pager\">{prev}<span class=\"muted\">Page {page}</span>{next}</div>")
}

thread_local! {
    static HEADER_ACTION: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Actions (trusted HTML) the next page's header shows at the right of its
/// title. Taken by [`take_header_action`], so it never leaks to another page.
pub(crate) fn set_header_action(html: &str) {
    HEADER_ACTION.with(|h| *h.borrow_mut() = html.to_string());
}

pub(crate) fn take_header_action() -> String {
    HEADER_ACTION.with(|h| std::mem::take(&mut *h.borrow_mut()))
}

/// The kit's final pass over a page body, so pages that predate it still
/// read as one product: an empty table becomes an empty state, a first card
/// heading that repeats the page title is dropped, plain submit buttons get
/// their kind and icon from their label, and a bare "New" link becomes a
/// primary button.
pub(crate) fn tidy(body: &str, title: &str) -> String {
    let mut out = drop_repeated_heading(body, title);
    out = empty_tables(&out);
    out = style_buttons(&out);
    new_links(&out)
}

/// A bare `<a href="...">New</a>` becomes a primary button.
fn new_links(body: &str) -> String {
    const OPEN: &str = "<a href=\"";
    const TAIL: &str = "\">New</a>";
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(t) = rest.find(TAIL) {
        let Some(o) = rest[..t].rfind(OPEN) else {
            break;
        };
        let href = &rest[o + OPEN.len()..t];
        if href.contains('"') || href.contains('<') {
            out.push_str(&rest[..t + TAIL.len()]);
        } else {
            out.push_str(&rest[..o]);
            out.push_str(&format!(
                "<a class=\"btn btn-primary\" href=\"{href}\">{}New</a>",
                icon("plus")
            ));
        }
        rest = &rest[t + TAIL.len()..];
    }
    out.push_str(rest);
    out
}

fn drop_repeated_heading(body: &str, title: &str) -> String {
    let want = format!("<div class=\"card\"><h2>{}</h2>", esc(title));
    if let Some(rest) = body.find(&want).map(|i| (i, i + want.len())) {
        // Only when it opens the body or follows another top-level block start.
        if rest.0 == 0 || body[..rest.0].ends_with("</div>") {
            return format!("{}<div class=\"card\">{}", &body[..rest.0], &body[rest.1..]);
        }
    }
    body.to_string()
}

fn empty_tables(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(i) = rest.find("<table") {
        let Some(len) = rest[i..].find("</table>") else {
            break;
        };
        let end = i + len + "</table>".len();
        let table = &rest[i..end];
        out.push_str(&rest[..i]);
        if table.contains("<td") || table.contains("<input") || table.contains("<button") {
            if out.ends_with("class=\"table-wrap\">") {
                out.push_str(table);
            } else {
                out.push_str("<div class=\"table-wrap\">");
                out.push_str(table);
                out.push_str("</div>");
            }
        } else {
            out.push_str(&empty_state("Nothing here yet.", None));
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn style_buttons(body: &str) -> String {
    const OPEN: &str = "<button type=\"submit\">";
    let mut out = String::with_capacity(body.len() + 512);
    let mut rest = body;
    while let Some(i) = rest.find(OPEN) {
        let after = i + OPEN.len();
        let Some(close) = rest[after..].find("</button>") else {
            break;
        };
        let label = &rest[after..after + close];
        out.push_str(&rest[..i]);
        if label.contains('<') {
            out.push_str(&rest[i..after + close + "</button>".len()]);
        } else {
            let l = label.to_ascii_lowercase();
            let first = l.split_whitespace().next().unwrap_or("");
            let kind = match first {
                "delete" | "remove" | "ban" | "kick" | "deactivate" | "unlink" | "close"
                | "reject" => "btn btn-danger",
                "save" | "create" | "open" | "send" | "add" | "publish" | "show" | "search"
                | "apply" | "set" | "update" | "warn" | "approve" | "host" | "join" | "link" => {
                    "btn btn-primary"
                }
                _ => "btn",
            };
            let ic = icon_for_label(label);
            let icon = if ic.is_empty() {
                String::new()
            } else {
                icon(ic)
            };
            out.push_str(&format!(
                "<button type=\"submit\" class=\"{kind}\">{icon}{label}</button>"
            ));
        }
        rest = &rest[after + close + "</button>".len()..];
    }
    out.push_str(rest);
    out
}

/// Component rules, appended after the base sheet. Tokens (`--surface`,
/// `--border`, `--accent`, ...) come from the base sheet's `:root`, which
/// switches for dark mode.
pub(crate) const CSS: &str = "
:root { --s1: 0.25rem; --s2: 0.5rem; --s3: 0.75rem; --s4: 1rem; --s5: 1.5rem;
        --radius: 0.4rem; --link: var(--accent); --zebra: rgba(127,127,127,0.07);
        --bad: #b42318; --warn: #9a6700; }
@media (prefers-color-scheme: dark) { :root { --bad: #ff7b72; --warn: #e3b341; } }
a { color: var(--link); text-decoration: none; }
.picker { position: relative; display: block; margin-top: 0.35rem; }
.picker .picker-btn { margin: 0; width: 100%; justify-content: flex-start; font-weight: 400; }
.picker .picker-btn::after { content: ''; margin-left: auto; flex: none; width: 0.45rem; height: 0.45rem; border-right: 2px solid currentColor; border-bottom: 2px solid currentColor;
  transform: translateY(-0.12rem) rotate(45deg); transition: transform 0.12s; opacity: 0.7; }
.picker .picker-btn[aria-expanded=true]::after { transform: translateY(0.12rem) rotate(-135deg); }
.card .empty { margin-bottom: 0; }
.picker-pop { position: absolute; z-index: 30; left: 0; right: 0; top: calc(100% + 0.25rem); background: var(--surface); border: 1px solid var(--border);
  border-radius: var(--radius); box-shadow: 0 8px 24px rgba(0,0,0,0.18); padding: 0.5rem; }
.picker-pop input { margin: 0 0 0.5rem; }
.picker-pop ul { list-style: none; margin: 0; padding: 0; max-height: 16rem; overflow-y: auto; }
.picker-pop li { display: flex; align-items: center; gap: 0.6rem; min-height: var(--tap); padding: 0 0.6rem; border-radius: 0.4rem; cursor: pointer; }
.picker-pop li:hover, .picker-pop li:focus { background: var(--code-bg); outline: none; }
a:hover { text-decoration: underline; }
.btn:hover, a.btn:hover { text-decoration: none; }
a:focus-visible, button:focus-visible, select:focus-visible, input:focus-visible {
  outline: 2px solid var(--accent); outline-offset: 2px; }
.btn, a.btn, a.btn:visited { display: inline-flex; align-items: center; justify-content: center; gap: 0.5rem; min-height: var(--tap); line-height: 1.3; padding: 0.55rem 1.1rem; border-radius: var(--radius);
  border: 1px solid var(--input-border); background: var(--surface); color: var(--text);
  text-decoration: none; font: inherit; font-weight: 500; cursor: pointer; }
a.btn { margin: 0; }
.btn .ic { font-size: 0.95em; }
.btn:hover { border-color: var(--accent); }
.btn-primary, a.btn-primary, a.btn-primary:visited { background: var(--accent); color: var(--accent-text); border-color: var(--accent); font-weight: 600; }
.btn-danger, a.btn-danger, a.btn-danger:visited { color: var(--bad); border-color: var(--bad); }
.badge.good { background: var(--ok); color: #fff; }
.badge.warn { background: var(--flash-bg); color: var(--flash-text); }
.badge.bad { background: var(--bad); color: #fff; }
tbody tr:nth-child(even) { background: var(--zebra); }
th { font-weight: 600; color: var(--muted); white-space: nowrap; }
.filter { display: flex; flex-wrap: wrap; align-items: center; gap: var(--s2); margin: 0 0 var(--s4); }
.filter label { margin: 0; display: flex; align-items: center; gap: var(--s2); }
.filter button { margin: 0; }
form.tuning { display: flex; flex-wrap: wrap; align-items: flex-end; gap: var(--s2) var(--s3); margin: 0; max-width: none; }
form.tuning label { display: grid; gap: 0.2rem; margin: 0; font-size: 0.85rem; }
form.tuning label:has(input[type=checkbox]) { display: flex; align-items: center; gap: var(--s2); }
form.tuning input { margin: 0; }
.filter input[type=text] { flex: 1 1 14rem; min-width: 0; margin: 0; }
@media (max-width: 40rem) { .filter { flex-direction: column; align-items: stretch; } .filter input[type=text], .filter label { width: 100%; flex: none; } .filter label select { flex: 1; } }
.seg { gap: var(--s1); }
.seg a, .seg a:visited { padding: 0.3rem 0.8rem; border: 1px solid var(--border); border-radius: 2rem;
  background: var(--surface); color: var(--text); text-decoration: none; font-size: 0.88rem; }
.seg a.on { background: var(--accent); border-color: var(--accent); color: var(--accent-text); font-weight: 600; }
.tabs { display: flex; flex-wrap: wrap; gap: 0 var(--s4); border-bottom: 1px solid var(--border); margin-bottom: var(--s4); }
.tabs a, .tabs a:visited { padding: 0.5rem 0; color: var(--muted); text-decoration: none; border-bottom: 2px solid transparent; }
.tabs a.on { color: var(--text); font-weight: 600; border-bottom-color: var(--accent); }
.empty { text-align: center; padding: 2rem var(--s4); color: var(--muted); border: 1px dashed var(--border);
  border-radius: var(--radius); margin-bottom: var(--s4); }
.pager { display: flex; align-items: center; gap: var(--s3); margin: var(--s4) 0; }
.error { display: block; margin-top: var(--s1); font-size: 0.85rem; }
@media (max-width: 40rem) {
  table.stack thead { display: none; }
  table.stack, table.stack tbody, table.stack tr, table.stack td { display: block; width: 100%; }
  table.stack.plain td::before { display: none; }
  table.stack tr:has(> th) { display: none; }
  table.stack tr { padding: var(--s2) 0; border-bottom: 1px solid var(--border); }
  table.stack td { border: none; padding: 0.15rem 0; }
  table.stack td::before { content: attr(data-label); display: inline-block; min-width: 6rem; color: var(--muted); font-size: 0.8rem; }
}
h1 + .lede, .lede { color: var(--muted); margin: -0.75rem 0 1.25rem; }
.stat-row { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(7rem, 100%), 1fr)); gap: var(--s3); margin-top: var(--s3); min-width: 0; }
.stat { background: var(--bg); border-radius: var(--radius); padding: var(--s3); min-width: 0; }
.stat b { display: block; font-size: 1.3rem; overflow-wrap: anywhere; word-break: break-word; }
.stat b.code { font-size: 0.85rem; font-weight: 600; line-height: 1.35; }
.stat .btn-copy { display: block; margin-top: var(--s2); min-height: 2rem; padding: 0.2rem 0.7rem; font-size: 0.8rem; text-transform: none; letter-spacing: 0; }
.card, .setup-card { min-width: 0; max-width: 100%; box-sizing: border-box; }
details > :not(summary) { min-width: 0; box-sizing: border-box; }
.stat span { color: var(--muted); font-size: 0.78rem; text-transform: uppercase; letter-spacing: 0.04em; }
.card-head { display: flex; align-items: center; justify-content: space-between; gap: var(--s3); flex-wrap: wrap; margin-bottom: var(--s3); }
.card-head h2 { margin: 0; }
.actions { display: flex; flex-wrap: wrap; gap: var(--s2); align-items: center; margin-top: var(--s4); }
.actions form, .actions .btn, .actions button { margin: 0; }
.setup-card { border-left: 4px solid var(--accent); }
.form-row { display: flex; flex-wrap: wrap; gap: var(--s3); align-items: flex-end; }
.form-row label { margin: 0; flex: 1 1 12rem; }
.form-row button { margin: 0; }
.form-row select { width: 100%; margin-top: 0.25rem; }
@media (max-width: 40rem) { .card { padding: var(--s4); } h1 { font-size: 1.4rem; } .card form:not(.inline):not(.filter) { max-width: none; } }
.card form:not(.inline):not(.filter) > label ~ button[type=submit]:not([class]) { background: var(--accent); border-color: var(--accent); color: var(--accent-text); font-weight: 600; }
.card form:not(.inline):not(.filter) > button[type=submit]:not([class]):hover { background: var(--accent-hover); }
td button:not([class]), td form > button:not([class]) { background: var(--surface) !important; color: var(--text) !important; border-color: var(--input-border) !important; font-weight: 500 !important; }
button.btn-danger, .btn-danger { background: transparent !important; color: var(--bad) !important; border-color: var(--bad) !important; }
button.btn-danger:hover { background: var(--bad) !important; color: #fff !important; }
.auth-wrap { max-width: 28rem; margin: 2rem auto; }
@media (max-width: 40rem) { .card { padding: var(--s4); } h1 { font-size: 1.4rem; } .card form:not(.inline):not(.filter) { max-width: none; } }
.cols { display: grid; grid-template-columns: repeat(auto-fit, minmax(12rem, 1fr)); gap: 1.5rem; }
.cols h3 { margin-top: 0 !important; }
.plain-list { list-style: none; margin: 0; padding: 0; }
.plain-list li { padding: 0.4rem 0; border-bottom: 1px solid var(--border); display: flex; align-items: center; gap: 0.5rem; }
.plain-list li:last-child { border-bottom: none; }
td .btn-primary, td button.btn-primary { background: var(--surface); color: var(--text); border-color: var(--input-border); font-weight: 500; }
td .btn-primary:hover { border-color: var(--accent); }
td > a.btn, td > form { margin: 0 0.4rem 0 0; }
td > :last-child { margin-right: 0; }
td form { display: inline-flex !important; align-items: center; vertical-align: middle; margin: 0; }
td :is(a.btn, button, .btn) { box-sizing: border-box; display: inline-flex; align-items: center; justify-content: center; gap: 0.4rem; vertical-align: middle;
  min-height: 2.25rem; padding: 0.3rem 0.8rem; font-size: 0.85rem; line-height: 1.3; font-weight: 500; margin: 0; white-space: nowrap;
  border: 1px solid var(--input-border); border-radius: var(--radius); }
td :is(a.btn-danger, button.btn-danger) { border-color: var(--bad); }
.card td form + form { margin-top: 0; }
/* Skin matching the project site: navy header, blue/teal accents, rounded lifted cards. */
header { background: radial-gradient(700px 200px at 90% -40%, rgba(37,99,235,0.55), transparent 60%), radial-gradient(500px 160px at 0% 140%, rgba(18,184,136,0.30), transparent 60%), linear-gradient(160deg, #0b1530, #12306e); border-bottom: 1px solid rgba(255,255,255,0.08); box-shadow: 0 4px 18px rgba(8,16,40,0.25); }
.mark { background: linear-gradient(135deg, var(--accent), var(--accent-2)); color: #fff; box-shadow: 0 4px 12px rgba(0,0,0,0.3); border-radius: 0.65rem; }
header nav a, header nav .link { border-radius: 999px; font-weight: 550; }
header nav a:hover, header nav .link:hover { background: rgba(255,255,255,0.12); }
header nav.primary a.on { background: rgba(255,255,255,0.16); color: #fff; box-shadow: none; }
.subnav { background: color-mix(in srgb, var(--surface) 90%, transparent); backdrop-filter: blur(10px); }
.subnav-inner a { border-radius: 999px; margin: 0.35rem 0; min-height: 2.25rem; border: none; }
.subnav-inner a:hover { background: var(--code-bg); }
.subnav-inner a.on { background: color-mix(in srgb, var(--accent) 13%, transparent); color: var(--accent); border: none; }
.sidenav a { border-radius: 999px; }
.sidenav a.on { background: color-mix(in srgb, var(--accent) 13%, transparent); color: var(--accent); box-shadow: none; }
main > .page-head, .admin-layout main > .page-head { padding-bottom: 1rem; border-bottom: 1px solid var(--border); }
h1 { font-weight: 800; letter-spacing: -0.025em; }
h1::after { content: ''; display: block; width: 3rem; height: 4px; margin-top: 0.6rem; border-radius: 4px; background: linear-gradient(90deg, var(--accent), var(--accent-2)); }
.page-head h1::after { margin-top: 0.5rem; }
h2 .ic { color: var(--accent); }
.card { border-radius: var(--card-radius); transition: box-shadow 0.15s, border-color 0.15s, transform 0.15s; }
.card:hover { border-color: color-mix(in srgb, var(--accent) 45%, var(--border)); box-shadow: var(--shadow-lift); }
.card-grid .card:hover { transform: translateY(-2px); }
.setup-card { border-left: 4px solid var(--accent); background: linear-gradient(90deg, color-mix(in srgb, var(--accent) 7%, var(--surface)), var(--surface) 40%); }
.stat { background: var(--code-bg); border: 1px solid var(--border); border-top: 3px solid var(--accent); border-radius: 0.6rem; }
.stat:nth-child(even) { border-top-color: var(--accent-2); }
.stat b { color: var(--text); }
.card.ok .v { color: var(--ok); }
.button, .btn-primary, a.btn-primary, a.btn-primary:visited, .card form:not(.inline):not(.filter) > label ~ button[type=submit]:not([class]) { border-radius: 0.65rem; background: var(--accent); border-color: var(--accent); color: var(--accent-text); transition: transform 0.12s, box-shadow 0.12s, background 0.12s; }
.button:hover, .btn-primary:hover, a.btn-primary:hover, .card form:not(.inline):not(.filter) > button[type=submit]:not([class]):hover { background: var(--accent-hover); transform: translateY(-1px); box-shadow: 0 8px 20px color-mix(in srgb, var(--accent) 35%, transparent); }
button, .btn, a.btn { border-radius: 0.65rem; }
button:hover, .btn:hover { border-color: var(--accent); color: var(--accent); }
.btn-primary:hover, .button:hover { color: var(--accent-text); }
.btn-danger:hover { color: var(--bad); border-color: var(--bad); }
input:focus, select:focus, textarea:focus { outline: none; border-color: var(--accent); box-shadow: 0 0 0 3px color-mix(in srgb, var(--accent) 25%, transparent); }
input[type=text], input[type=password], input[type=email], input[type=number], input[type=search], textarea, select { border-radius: 0.6rem; }
table { border-radius: 0.6rem; }
th { background: var(--code-bg); font-size: 0.72rem; }
th:first-child { border-top-left-radius: 0.5rem; } th:last-child { border-top-right-radius: 0.5rem; }
tbody tr:hover td { background: color-mix(in srgb, var(--accent) 6%, transparent); }
.badge { border: 1px solid var(--border); }
.badge.good, .badge.bad { border-color: transparent; }
.seg a { transition: border-color 0.12s, color 0.12s; }
.seg a:hover { border-color: var(--accent); color: var(--accent); }
.tabs a.on { color: var(--accent); }
.empty { background: color-mix(in srgb, var(--accent) 4%, transparent); border-radius: var(--card-radius); }
code { background: var(--code-bg); border: 1px solid var(--border); }
fieldset.add-key { border-radius: var(--card-radius); }
details > summary { cursor: pointer; font-weight: 600; }
.flash { border-radius: 0.75rem; border: 1px solid color-mix(in srgb, var(--flash-text) 20%, transparent); }
";
