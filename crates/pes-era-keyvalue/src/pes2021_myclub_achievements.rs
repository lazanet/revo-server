//! PES 2021's myClub achievements: progress per category, milestones and
//! their presents. `docs/pes2021-community-myclub.md`, "Achievements".
//!
//! # What was read
//!
//! - `achievement_category` is looked up in a 25-entry table whose slot 0 is
//!   `NONE`, one slot before the table
//!   `corpus/pes2021/reference/enum-tables.txt` lists at `0x143801898` (READ:
//!   getter `0x141b9f8e0` reads `0x143801890`, which the initializer stores at
//!   `0x14021b5ed` from the string `NONE`; the reply handlers loop below
//!   `0x19`).
//! - The client itself reports four categories with
//!   `CMD_SET_MYCLUB_ACHIEVEMENT` (READ, the index each caller stores at the
//!   command's `+0x120`): `SET_CLOUD_MATCH_SQUAD` (`0x1413c49f0`),
//!   `CHECK_TACTICS_COMPARISON_MENU` (`0x140aa7fb0`),
//!   `GET_JUST_ONE_PLAYER_BY_SCOUT` (`0x1413ea0a0`, when a scout set leaves
//!   one candidate) and `PERFECT_TEAM_SPIRIT` (`0x1413e7650`). Every other
//!   category is the server's to count.
//! - `CMD_RECV_MYCLUB_ACHIEVEMENT_BONUS` sends `is_all` `YES` with no
//!   category, or one category and `NO` (READ, `0x1410bc220`). Its handler
//!   (`0x1410bc370`) reads one `recv_achievement_list` element per present
//!   received, converts `achievement_bonus.present` as every present is
//!   converted and updates the category's `received_milestone_level` and
//!   `received_all` itself. The dialog then refetches
//!   `CmdGetMyclubUserInfo` (READ, `0x140d1de10`), so a received bonus is
//!   already in the balances: it is given at once, not through the box.
//! - `CMD_SEND_MYCLUB_READ_ACHIEVEMENTLIST` sends the categories it shows as
//!   `achievement_category_list`, or `NONE` alone (READ, `0x1410b9490`).
//!
//! # What is CHOSEN
//!
//! The milestones and presents (`[[myclub.achievements]]`); `is_new` set when
//! a milestone is reached and cleared when the list is read; `achievement_id`
//! the category's index times 100 plus the milestone's level; the main
//! menu's `achievement_info` counts (`achievement_not_recieved_num` reached
//! and not received, `achievement_num` reached, `achievement_total_num`
//! every milestone).
//!
//! Where those counts go is READ: the `CMD_GET_MYCLUB_MAINMENU_INFO` handler
//! (`0x1410aecb0`) copies `achievement_num` and `achievement_total_num` into
//! the myClub data's `+0x2c`/`+0x30`, and the Records screen
//! (`OnlineMyClubAchievementList`, built at `0x140d11230`) makes its header
//! widget in mode 1, which prints those two as "Progress x/y"
//! (`0x140c56750`, `0x140c56970`). That `achievement_num` counts milestones
//! reached rather than received is CHOSEN: each row of the same screen shows
//! progress by reaching (`0x140d123a0` prints `min(value, target)/target`),
//! and the header then agrees with the rows.

use pes_proto::{KvMessage, KvValue};

use crate::pes2021_myclub_book::{Book, Economy, Origin};
use crate::pes2021_myclub_config::AchievementConfig;
use crate::pes2021_myclub_presents::{apply, from_config, present_record, FAIL_FULL};

/// `achievement_category`, in index order (module note).
pub const CATEGORIES: [&str; 25] = [
    "NONE",
    "RECV_PRESENT",
    "PLAY_VSCOM_MATCH",
    "JOIN_VSCOM_COMPE",
    "PLAY_CASUAL_MATCH",
    "PLAY_CLAN_MATCH",
    "PLAY_RANK_MATCH_COACH",
    "PLAY_RANK_MATCH",
    "JOIN_EVENT_COMPE",
    "GET_PLAYER_BY_AGENT",
    "GET_PLAYER_BY_SCOUT",
    "GET_PLAYER_BY_RENTAL",
    "GET_COACH",
    "EXTEND_PLAYER_CONTRACT",
    "RECOVERY_ITEM_USE",
    "TRAINING_PLAYER",
    "CREATE_SQUAD",
    "SET_CLOUD_MATCH_SQUAD",
    "SET_AVATAR",
    "CHECK_TACTICS_COMPARISON_MENU",
    "PLAY_SPECIAL_MATCH",
    "GET_SKILL_RANK",
    "SUCCESSFUL_BID_SCOUT",
    "GET_JUST_ONE_PLAYER_BY_SCOUT",
    "PERFECT_TEAM_SPIRIT",
];

/// The categories the client reports itself (module note).
pub const CLIENT_REPORTED: [&str; 4] = [
    "SET_CLOUD_MATCH_SQUAD",
    "CHECK_TACTICS_COMPARISON_MENU",
    "GET_JUST_ONE_PLAYER_BY_SCOUT",
    "PERFECT_TEAM_SPIRIT",
];

pub fn category_index(text: &str) -> Option<i64> {
    CATEGORIES.iter().position(|c| *c == text).map(|i| i as i64)
}

fn configured<'a>(econ: &'a Economy, category: &str) -> Option<&'a AchievementConfig> {
    econ.catalogue
        .config
        .achievements
        .iter()
        .find(|a| a.category == category)
}

/// Count `by` more toward `category`, when it is configured.
pub fn progress(econ: &Economy, book: &mut Book, category: &str, by: i64) {
    let (Some(a), Some(index)) = (configured(econ, category), category_index(category)) else {
        return;
    };
    if by <= 0 || !book.exists() {
        return;
    }
    let state = book.achievements.entry(index).or_default();
    let before = state.value;
    state.value += by;
    if a.milestones
        .iter()
        .any(|m| before < m.target && m.target <= state.value)
    {
        state.is_new = true;
    }
}

fn yes(b: bool) -> &'static str {
    if b {
        "YES"
    } else {
        "NO"
    }
}

/// A milestone's present as the lists carry it.
fn milestone_present(econ: &Economy, index: i64, level: usize, a: &AchievementConfig) -> KvMessage {
    let cat = &econ.catalogue;
    let mut p = from_config(cat, &a.milestones[level].present, Origin::Grant, 0, 0);
    p.id = index * 100 + level as i64 + 1;
    let mut m = present_record(cat, &p);
    m.set_text("name", &format!("Achievement: {}", a.category))
        .set_text("title", &format!("Achievement: {}", a.category));
    m
}

/// `CMD_GET_MYCLUB_ACHIEVEMENTLIST` (READ, decoder `0x141c2a4b0`).
pub fn achievement_list(econ: &Economy, book: &Book, reply: &mut KvMessage) {
    let list: Vec<KvMessage> = econ
        .catalogue
        .config
        .achievements
        .iter()
        .filter_map(|a| {
            let index = category_index(&a.category)?;
            let state = book.achievements.get(&index).copied().unwrap_or_default();
            let milestones: Vec<KvMessage> = a
                .milestones
                .iter()
                .enumerate()
                .map(|(n, m)| {
                    let mut e = KvMessage::new();
                    e.set_num("target_value", m.target)
                        .set_record("present", milestone_present(econ, index, n, a));
                    e
                })
                .collect();
            let mut e = KvMessage::new();
            e.set_text("achievement_category", &a.category)
                .set_num("milestone_list_num", milestones.len() as i64)
                .set_list("milestone_list", milestones)
                .set_text(
                    "received_all",
                    yes(state.received >= a.milestones.len() as i64),
                )
                .set_num("value", state.value)
                .set_num("received_milestone_level", state.received)
                .set_text("is_new", yes(state.is_new));
            Some(e)
        })
        .collect();
    reply.set_num("achievement_list_num", list.len() as i64);
    reply.set_list("achievement_list", list);
}

/// `CMD_RECV_MYCLUB_ACHIEVEMENT_BONUS` (READ, decoder `0x141c4b050`): every
/// milestone reached and not yet received, in the category named or in all,
/// given at once. A present that does not fit stops its category there.
pub fn receive(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) {
    let all = request.text("is_all") == Some("YES");
    let named = request.text("achievement_category").unwrap_or("");
    let mut list = Vec::new();
    for a in &econ.catalogue.config.achievements {
        if !all && a.category != named {
            continue;
        }
        let Some(index) = category_index(&a.category) else {
            continue;
        };
        loop {
            let state = book.achievements.get(&index).copied().unwrap_or_default();
            let level = state.received as usize;
            let Some(m) = a.milestones.get(level).filter(|m| state.value >= m.target) else {
                break;
            };
            let present = from_config(&econ.catalogue, &m.present, Origin::Grant, 0, 0);
            if apply(econ, book, &present, now) == FAIL_FULL {
                break;
            }
            let state = book.achievements.entry(index).or_default();
            state.received += 1;
            let received = state.received;
            let mut bonus = KvMessage::new();
            bonus
                .set_record("present", milestone_present(econ, index, level, a))
                .set_num("achievement_id", index * 100 + received);
            let mut e = KvMessage::new();
            e.set_text("achievement_category", &a.category)
                .set_record("achievement_bonus", bonus)
                .set_text("received_all", yes(received >= a.milestones.len() as i64))
                .set_num("received_milestone_level", received);
            list.push(e);
        }
    }
    reply.set_list("recv_achievement_list", list);
}

/// `CMD_SET_MYCLUB_ACHIEVEMENT`: one more toward a category the client
/// reports. Any other is acknowledged and not counted, so a client cannot
/// count what the server does.
pub fn set_achievement(econ: &Economy, book: &mut Book, request: &KvMessage) {
    if let Some(category) = request
        .text("achievement_category")
        .filter(|c| CLIENT_REPORTED.contains(c))
    {
        progress(econ, book, category, 1);
    }
}

/// `CMD_SEND_MYCLUB_READ_ACHIEVEMENTLIST`: the categories shown are read.
pub fn read(book: &mut Book, request: &KvMessage) {
    let named: Vec<String> = match request.get("achievement_category_list") {
        Some(KvValue::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        Some(KvValue::Text(t)) => vec![t.clone()],
        _ => Vec::new(),
    };
    for name in named {
        if let Some(state) = category_index(&name).and_then(|i| book.achievements.get_mut(&i)) {
            state.is_new = false;
        }
    }
}

/// `achievement_info` for `CMD_GET_MYCLUB_MAINMENU_INFO` (module note).
pub fn summary(econ: &Economy, book: &Book) -> KvMessage {
    let (mut waiting, mut reached_all, mut total) = (0, 0, 0);
    for a in &econ.catalogue.config.achievements {
        let state = category_index(&a.category)
            .and_then(|i| book.achievements.get(&i))
            .copied()
            .unwrap_or_default();
        let reached = a
            .milestones
            .iter()
            .filter(|m| state.value >= m.target)
            .count() as i64;
        waiting += (reached - state.received).max(0);
        reached_all += reached;
        total += a.milestones.len() as i64;
    }
    let mut m = KvMessage::new();
    m.set_num("achievement_not_recieved_num", waiting)
        .set_num("achievement_num", reached_all)
        .set_num("achievement_total_num", total);
    m
}
