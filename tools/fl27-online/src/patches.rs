//! What the FL27 fix changes, as pure functions over the archives' bytes.
//!
//! FL27 (a PES 2021 total conversion) turned PES 2021's online modes off in
//! data, not in its executable (READ, 2026-11-03, by diffing its packs against
//! a retail install). Its top-menu flow scripts point the online entries, and
//! a few stock ones, at other screens or back at the top menu, and its string
//! table renames those entries in place or blanks them to a single space,
//! which hides them. The entries keep their places in the menu.
//!
//! The fix makes the menu a superset of both: every route FL27 changed goes
//! back to retail's, and every entry it renamed onto a changed route or
//! blanked gets its mode's name back. Every screen FL27 had put on those
//! entries is a stock screen that retail reaches another way, and those ways
//! are kept or repaired here (READ from both installs' flows):
//!
//! | FL27 entry      | Screen                          | Stock route                          |
//! |-----------------|---------------------------------|--------------------------------------|
//! | Training        | `Tutorial/TutorialUgcCheckJoinMode` | `04_tutorial`, unchanged          |
//! | Commentary      | `Option/SysSettings/Lang/MenuCommentary` | Settings, Language (`10_language`) |
//! | Menu Language   | `Option/SysSettings/Lang/MenuInGameText` | Settings, Language              |
//! | Volume Settings | `Option/SysSettings/MenuSound`  | Settings (`04_sound`), unchanged     |
//! | Music           | `Option/OpSoundTrack`           | Options (`02_soundtrack`)            |
//! | Load Replay     | `Match/MatchDirectReplay`       | Options, Replay Gallery (below)      |
//! | Game Options    | `TopMenu/TopMenuOptionSub`      | Options (`22_option`)                |
//! | Crashout!       | `ProcExit`                      | `24_Exit`, unchanged                 |
//! | (event 31)      | `Option/OpResultCOM`            | Options (`03_resultcom`)             |
//!
//! Entries FL27 renamed without rerouting keep FL27's names (Statistics reads
//! "Gallery", Data Pack Update "Update"), and so do its tiles and captions,
//! apart from the online tile.

use pes_gamedata::{cpk_write, esys, str21};

/// The archives this changes, by file name in the game's `Data` folder.
#[cfg(not(retail_layout))]
pub const ARCHIVES: &[&str] = &["dt16_all.cpk", "dt20_eng_x64.cpk"];
#[cfg(retail_layout)]
pub const ARCHIVES: &[&str] = &["dt16_all.cpk", "dt20_eng_x64.cpk", "dt11_x64.cpk"];

/// Retail PES 2021's top-menu layout, stored as its `dt11_x64.cpk` keeps it,
/// when the build was given one (see `build.rs`). It puts back the two tiles
/// FL27's layout drops, myClub and Statistics (OBSERVED, 2026-11-03: with it
/// FL27 shows retail's seven tiles in FL27's own theme).
#[cfg(retail_layout)]
const RETAIL_LAYOUT: &[u8] = include_bytes!("../vendor/topModeSelectDMM.bin");
const LAYOUT: &str = "common/menu/general/topModeSelectDMM.bin";

const TOP_MENU: &str = "common/script/flow/TopMenu/TopMenuNew.json";
const MODE_INIT: &str = "common/script/flow/TopMenu/TopMenuModeInit.json";
const OPTIONS: &str = "common/script/flow/TopMenu/TopMenuOptionSub.json";
const SETTINGS: &str = "common/script/flow/Option/SysSettings/Menu.json";
const LANGUAGE: &str = "common/script/flow/Option/SysSettings/Lang/MenuLanguage.json";
const COMMENTARY: &str = "common/script/flow/Option/SysSettings/Lang/MenuCommentary.json";

/// Flow events put back to retail's targets: (entry, event, target). The
/// targets are flow node names, facts about the game's own scripts; FL27's
/// are in the comments.
pub const ROUTES: &[(&str, &str, &str)] = &[
    (MODE_INIT, "1_mode_online", "Online/Login/LoginFlow"), // TopMenu/TopMenu
    (TOP_MENU, "06_myclub", "TopMenu/TopMenuModeInit"),     // the tutorial
    (TOP_MENU, "07_rankmatch", "TopMenu/TopMenuModeInit"),  // commentary language
    (TOP_MENU, "08_online_coop", "TopMenu/TopMenuModeInit"), // sound settings
    (TOP_MENU, "09_compeonline", "TopMenu/TopMenuModeInit"), // TopMenu/TopMenu
    (TOP_MENU, "10_pesleague", "TopMenu/TopMenuModeInit"),  // TopMenu/TopMenu
    (TOP_MENU, "11_quick", "TopMenu/TopMenuModeInit"),      // the soundtrack
    (TOP_MENU, "12_freelobby", "TopMenu/TopMenuModeInit"),  // replays
    (TOP_MENU, "13_multilobby", "TopMenu/TopMenuModeInit"), // TopMenu/TopMenu
    (TOP_MENU, "14_onlinewatch", "TopMenu/TopMenuModeInit"), // TopMenu/TopMenu
    (TOP_MENU, "18_info", "TopMenu/TopMenuModeInit"),       // replays
    (TOP_MENU, "19_replaygallery", "Match/MatchDirectReplay"), // TopMenu/TopMenu
    (TOP_MENU, "20_onlinesettings", "TopMenu/TopMenuModeInit"), // in-game text language
    (TOP_MENU, "22_option", "TopMenu/TopMenuOptionSub"),    // ProcExit
    (
        TOP_MENU,
        "23_liveUpdate",
        "Edit/DataManagement/EditLiveUpdateLogin",
    ), // the options
    (
        TOP_MENU,
        "26_coop_roomlist",
        "Online/CoopMatch/CoopMenuClanMatchRoomList",
    ), // TopMenu/TopMenu
    (
        TOP_MENU,
        "27_notification_movie",
        "TopMenu/TopMenuNotificationMovie",
    ), // TopMenu/TopMenu
    (TOP_MENU, "28_eulalist", "TopMenu/TopMenuPreEulaList"), // TopMenu/TopMenu
    (
        TOP_MENU,
        "29_featured_player",
        "TopMenu/TopMenuFeaturedPlayerList",
    ), // TopMenu/TopMenu
    (
        TOP_MENU,
        "30_legend_player",
        "TopMenu/TopMenuLegendPlayerList",
    ), // TopMenu/TopMenu
    (
        TOP_MENU,
        "31_liveinfo",
        "Online/Information/InformationLiveUpdate",
    ), // Option/OpResultCOM
    (
        TOP_MENU,
        "32_iconic_moment_player",
        "TopMenu/TopMenuIconicMomentPlayerList",
    ), // TopMenu/TopMenu
    (OPTIONS, "04_credit", "Option/OpCredit"),              // TopMenu/TopMenu
    // FL27's menu has no Replay Gallery entry, so its replays lived on the
    // slot that is the Friendly Match Lobby again. Options' Help entry is an
    // Xbox one that leads back to the top menu in retail and FL27 alike; it
    // becomes the replay screen (and its label Replay Gallery, see EDITS).
    (OPTIONS, "05_xb1help", "Match/MatchDirectReplay"), // TopMenu/TopMenu
    (SETTINGS, "00_theme", "Option/SysSettings/MenuThemeSetting"), // TopMenu/TopMenu
    (LANGUAGE, "return", "Option/SysSettings/Menu"),    // Option/SysSettings/ProcDataSave
    (COMMENTARY, "return", "Option/SysSettings/Lang/MenuLanguage"), // Option/SysSettings/ProcDataSave
];

/// Text edits in flow scripts: (entry, old, new), each `old` occurring once.
/// A menu flow names each entry's label in its `string.choice` list.
pub const EDITS: &[(&str, &str, &str)] = &[
    // Options' sixth entry: the shared "Help" string, then Replay Gallery.
    (OPTIONS, "\"ALL1_C_048\"", "\"TERMPES_C_169\""),
];

/// Labels: (block, id, text). The ids are READ, as the ones FL27 renamed onto
/// a changed route or blanked; the text is each mode's name, and the online
/// tile's caption is this project's wording.
pub const LABELS: &[(&str, u32, &str)] = &[
    ("TermpesC", 309, "eFootball"),
    ("Mdsl1T", 395, "Play other users online."),
    ("TermpesC", 156, "myClub"),
    ("TermpesC", 294, "Quick Match"),
    ("TermpesC", 295, "Online Divisions"),
    ("TermpesC", 296, "Online Co-op"),
    ("TermpesC", 297, "Matchday"),
    ("TermpesC", 298, "Online Tournament"),
    ("TermpesC", 289, "Friendly Match Lobby"),
    ("TermpesC", 290, "Team Play Lobby"),
    ("TermpesC", 300, "Online Stats"),
    ("Mdsl1W", 614, "Online Information"),
    ("TermpesC", 170, "Online Settings"),
    ("TermpesC", 169, "Replay Gallery"),
    ("TermpesC", 173, "Options"),
    ("TermpesC", 302, "Apply latest Live Update"),
    ("TermpesC", 153, "Friendly Match Lobby"),
    ("TermpesC", 154, "Team Play Lobby"),
    ("TermpesC", 213, "Online Match Lobby"),
];

const STRINGS: &str = "eng/string/all.str";

/// The patched archive for `name`, or why it could not be made. `None` means
/// this fix does not touch that archive.
pub fn patch_archive(name: &str, bytes: &[u8]) -> Option<Result<Vec<u8>, String>> {
    let name = name.to_ascii_lowercase();
    if name == "dt16_all.cpk" {
        Some(patch_routes(bytes))
    } else if name == "dt20_eng_x64.cpk" {
        Some(patch_labels(bytes))
    } else if cfg!(retail_layout) && name == "dt11_x64.cpk" {
        Some(patch_layout(bytes))
    } else {
        None
    }
}

fn patch_routes(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let cpk = pes_gamedata::cpk::Cpk::from_bytes(bytes).map_err(|e| e.to_string())?;
    let mut replacements: Vec<(&str, Vec<u8>)> = Vec::new();
    let entries = ROUTES.iter().map(|r| r.0).chain(EDITS.iter().map(|e| e.0));
    for entry in entries {
        if replacements.iter().any(|(p, _)| *p == entry) {
            continue;
        }
        let e = cpk.find(entry).ok_or_else(|| format!("no {entry}"))?;
        let mut text = String::from_utf8(cpk.read_from(bytes, e).map_err(|e| e.to_string())?)
            .map_err(|_| format!("{entry} is not UTF-8"))?;
        for (_, event, target) in ROUTES.iter().filter(|(p, _, _)| *p == entry) {
            text = retarget(&text, event, target)
                .ok_or_else(|| format!("{entry}: no event {event}"))?;
        }
        for (_, old, new) in EDITS.iter().filter(|(p, _, _)| *p == entry) {
            if text.matches(old).count() != 1 {
                return Err(format!("{entry}: {old} does not occur exactly once"));
            }
            text = text.replacen(old, new, 1);
        }
        replacements.push((entry, text.into_bytes()));
    }
    cpk_write::repack(bytes, &replacements)
}

#[cfg(retail_layout)]
fn patch_layout(bytes: &[u8]) -> Result<Vec<u8>, String> {
    cpk_write::repack(bytes, &[(LAYOUT, RETAIL_LAYOUT.to_vec())])
}

#[cfg(not(retail_layout))]
fn patch_layout(_: &[u8]) -> Result<Vec<u8>, String> {
    Err(format!("no retail {LAYOUT} in this build"))
}

fn patch_labels(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let cpk = pes_gamedata::cpk::Cpk::from_bytes(bytes).map_err(|e| e.to_string())?;
    let e = cpk.find(STRINGS).ok_or("no string table")?;
    let stored = cpk.read_from(bytes, e).map_err(|e| e.to_string())?;
    let mut table = str21::parse(&esys::unwrap(&stored)?)?;
    for (block, id, text) in LABELS {
        if !str21::set(&mut table, block, *id, text) {
            return Err(format!("no string {block}#{id}"));
        }
    }
    let rebuilt = esys::rewrap_like(&stored, &str21::build(&table));
    cpk_write::repack(bytes, &[(STRINGS, rebuilt)])
}

/// Point one event of a flow script at `target`, keeping the rest of the text
/// as it is. The scripts are JSON with one object per event, each holding its
/// own `"to"`; the first `"to"` after the event's key is that event's.
pub fn retarget(text: &str, event: &str, target: &str) -> Option<String> {
    let key = format!("\"{event}\"");
    let at = text.find(&key)? + key.len();
    let to = at + text[at..].find("\"to\"")?;
    let open = to + 4 + text[to + 4..].find('"')? + 1;
    let close = open + text[open..].find('"')?;
    // The key found must be the event's own, inside its object, not a later one.
    if text[at..to].contains('}') {
        return None;
    }
    Some(format!("{}{}{}", &text[..open], target, &text[close..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLOW: &str = "{\n\t\"events\":{\n\t\t\"06_myclub\":{\n\t\t\t\"to\":\"Tutorial/TutorialUgcCheckJoinMode\",\n\t\t\t\"go\":\"forward\"\n\t\t},\n\t\t\"07_rankmatch\":{\n\t\t\t\"to\":\"Option/SysSettings/Lang/MenuCommentary\",\n\t\t\t\"go\":\"forward\"\n\t\t}\n\t}\n}\n";

    #[test]
    fn retarget_changes_only_the_named_event() {
        let out = retarget(FLOW, "07_rankmatch", "TopMenu/TopMenuModeInit").unwrap();
        assert!(out.contains("\"07_rankmatch\":{\n\t\t\t\"to\":\"TopMenu/TopMenuModeInit\""));
        assert!(out.contains("\"to\":\"Tutorial/TutorialUgcCheckJoinMode\""));
        assert_eq!(
            out.len(),
            FLOW.len() - "Option/SysSettings/Lang/MenuCommentary".len()
                + "TopMenu/TopMenuModeInit".len()
        );
        assert!(retarget(FLOW, "99_none", "x").is_none());
    }

    #[test]
    fn an_archive_this_fix_does_not_know_is_left_alone() {
        assert!(patch_archive("dt12_g4.cpk", b"").is_none());
        assert!(patch_archive("DT16_ALL.CPK", b"not a cpk")
            .unwrap()
            .is_err());
    }
}
