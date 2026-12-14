//! Which of PES 2013's community and competition-league commands an earlier
//! title can be served by the same handlers.
//!
//! PES 2010, 2011 and 2012 carry the same `COMMU_*` and `COMPLG_*` commands as
//! PES 2013 under mostly the same names. What is READ for them is each
//! client's request side only: `corpus/pes201{0,1,2}/reference/message-table.txt`
//! lists the keys every send site builds. Their reply parsers have not been
//! read, so a reply cannot be compared.
//!
//! A command is listed here when the title's request has the keys, with the
//! types, that PES 2013's `corpus/pes2013/reference/command-schema.txt` gives
//! for it, bar the fields in [`UNREAD_2013_ONLY`] that the handlers never read.
//! The handlers then read the same request fields. The reply is PES 2013's
//! shape and is INFERRED to match, which is why these commands are reported as
//! [`crate::service::Fidelity::Partial`] for the earlier titles.
//!
//! A command whose request differs (`CMD_CREATE_COMMU` sends `invite_only`
//! where PES 2013 sends `commu_card_open_level`, `CMD_SEARCH_COMMU` has no
//! sort fields, and so on) is not listed. Nothing READ says what its reply
//! carries, so it keeps the catalog's default answer. The full table is
//! `docs/pes2010-2012-community-ml.md`.
//!
//! `CMD_SET_COMPLG_TEAM` shows no keys in any table: the team record is built
//! outside any literal key the table scan sees. PES 2011's was OBSERVED on a
//! retail client (2026-10-15): `team_id`, `team_name`, `member_num` and a
//! `member` list, the fields PES 2013's handler reads, and PES 2012's the
//! same (OBSERVED the same day), so it is served for both; PES 2010's is not
//! seen and keeps the default. Without
//! it the World never learns the team, and the qualifying search is refused.
//!
//! Master League needs no list: [`crate::pes2013_ml::Pes2013MlHandler`] is
//! already bound for all four titles, and its request fields are read by name.

use pes_proto::Title;

const COMMU_2010: &[&str] = &[
    "CMD_GET_COMMU_INFO",
    "CMD_GET_JOINEDCOMMULIST",
    "CMD_JOIN_COMMU",
    "CMD_SET_CURRENT_COMMU",
    "CMD_RESET_CURRENT_COMMU",
];

const COMPE_2010: &[&str] = &[
    "CMD_JOIN_COMPLG",
    "CMD_GET_COMPLG_KIND_LIST",
    "CMD_GET_COMPLG_LIST",
    "CMD_GET_COMPLG_TITLEHOLDER",
    "CMD_LEAVE_COMPLG",
    "CMD_GET_COMPLG_INFO",
    "CMD_GET_COMPLG_TEAM_DATA",
    "CMD_GET_COMPLG_MYENTRY_COMPEID",
    "CMD_GET_COMPLG_TOURNAMENT",
    "CMD_GET_COMPLG_PRE_RESULTS",
    "CMD_GET_COMPLG_COMMENDATION_DATA",
    "CMD_GET_COMPLG_PLAYOFF_RESULTS",
    "CMD_GET_COMPLG_MYRESULTS",
    "CMD_GET_COMPLG_GOALRANKING",
    "CMD_GET_COMPLG_ASSISTRANKING",
];

const COMMU_2011: &[&str] = &[
    "CMD_GET_COMMU_INFO",
    "CMD_GET_JOINEDCOMMULIST",
    "CMD_JOIN_COMMU",
    "CMD_SET_CURRENT_COMMU",
    "CMD_RESET_CURRENT_COMMU",
    // PES 2011's own member list, answered with its own record
    // (`crate::pes2011_commu`).
    crate::pes2011_commu::MEMBER_LIST,
    // Its request has other keys than PES 2013's (`keyword` and `index` are
    // the ones read); answered with PES 2011's record.
    "CMD_SEARCH_COMMU",
    // The league commands (`crate::pes2011_commu_league`).
    "CMD_CREATE_COMMU_LEAGUE",
    "CMD_GET_COMMU_LEAGUELIST",
    "CMD_GET_COMMU_PASTLEAGUELIST",
    "CMD_GET_COMMU_PASTLEAGUERESULT",
    "CMD_GET_COMMU_LEAGUEENTRYCELLINFO",
    "CMD_JOIN_COMMU_LEAGUE",
    "CMD_LEAVE_COMMU_LEAGUE",
    "CMD_DEL_COMMU_LEAGUEMEMBER",
    "CMD_END_COMMU_LEAGUE",
    "CMD_ENTRY_COMMU_LEAGUECELL",
    "CMD_GET_COMMU_COMPERANKING",
    "CMD_GET_COMMU_COMPERESULT",
    "CMD_GET_COMMU_GOALRANKING",
    "CMD_GET_COMMU_ASSISTRANKING",
    "CMD_REQWATCHL_COMMU_COMPEMEMBERLIST",
    // Rankings and match results (`crate::pes2011_commu_ranks`).
    "CMD_GET_COMMU_MEMBERRANKING",
    "CMD_GET_COMMU_TEAMRANKING",
    "CMD_GET_COMMU_MEMBERSRESULTS",
    "CMD_GET_COMMU_MEMBERSRESULTS_VS",
    "CMD_GET_COMMU_TEAMRESULTS",
    "CMD_GET_COMMU_TEAMRESULTS_VS",
    "CMD_SET_COMMU_MATCHINFO",
    // The league team (`crate::pes2011_commu_team`).
    "CMD_SET_COMMU_TEAM",
    "CMD_GET_COMMU_TEAM",
    // Challenges and the versus boards (`crate::pes2011_commu_versus`).
    "CMD_SEARCH_COMMU_BYRANKING",
    // The live challenge flow (`crate::pes2011_commu_challenge`).
    "CMD_APPLY_COMMU_MATCH",
    "CMD_REPLY_COMMU_MATCH",
    "CMD_CANCEL_COMMU_MATCH",
    "CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST",
    "CMD_REQWATCHL_COMMU_MATCHLIST",
];

const COMPE_2011: &[&str] = &[
    "CMD_JOIN_COMPLG",
    "CMD_GET_COMPLG_KIND_LIST",
    "CMD_GET_COMPLG_MATCH_START_TIME",
    "CMD_LEAVE_COMPLG",
    "CMD_REQWATCH_COMPLG_PLAYERNUM",
    "CMD_GET_COMPLG_LIST",
    "CMD_GET_COMPLG_INFO",
    "CMD_GET_COMPLG_TEAM_DATA",
    "CMD_GET_COMPLG_MYENTRY_COMPEID",
    "CMD_GET_COMPLG_TOURNAMENT",
    "CMD_GET_COMPLG_PLAYOFF_MATCH",
    "CMD_GET_COMPLG_PRE_RESULTS",
    "CMD_GET_COMPLG_TEAMRANKING",
    "CMD_GET_COMPLG_COMMENDATION_DATA",
    "CMD_GET_COMPLG_PLAYOFF_RESULTS",
    "CMD_GET_COMPLG_MYRESULTS",
    "CMD_REQWATCHL_COMPLG_MATCHLIST",
    "CMD_GET_COMPLG_TITLEHOLDER",
    "CMD_GET_COMPLG_GOALRANKING",
    "CMD_GET_COMPLG_ASSISTRANKING",
    "CMD_SET_COMPLG_TEAM",
];

const COMMU_2012: &[&str] = &[
    // Answered with nothing to recommend (`crate::pes2013_commu`).
    "CMD_GET_COMMU_INDUCEMENT",
    // Answered from the World with PES 2012's record
    // (`crate::pes2011_commu::render_2012`).
    "CMD_GET_COMMU_CARD",
    // PES 2012's own commands (`crate::pes2013_commu_reads`).
    crate::pes2013_commu_reads::WATCH_REMOVAL,
    crate::pes2013_commu_reads::MODE_COUNT,
    // Its request adds sort keys to PES 2011's; `keyword` and `index` are the
    // ones read. Answered with PES 2012's record (`crate::pes2011_commu`).
    "CMD_SEARCH_COMMU",
    // Adds `via` to PES 2013's request, which the handler does not read.
    // Without it the generic bridge took the join as an application, the
    // player was never a member, and the client paged the member list
    // forever looking for its own entry (OBSERVED, `0x56106c` READ).
    "CMD_JOIN_COMMU",
    "CMD_GET_COMMU_INFO",
    "CMD_GET_COMMU_MEMBERLIST",
    "CMD_GET_JOINEDCOMMULIST",
    "CMD_SET_CURRENT_COMMU",
    "CMD_RESET_CURRENT_COMMU",
    // The league commands (`crate::pes2011_commu_league`).
    "CMD_CREATE_COMMU_LEAGUE",
    "CMD_SET_COMMU_LEAGUE_OPTION",
    "CMD_GET_COMMU_LEAGUELIST",
    "CMD_GET_COMMU_PASTLEAGUELIST",
    "CMD_GET_COMMU_PASTLEAGUERESULT",
    "CMD_GET_COMMU_LEAGUEENTRYCELLINFO",
    "CMD_JOIN_COMMU_LEAGUE",
    "CMD_LEAVE_COMMU_LEAGUE",
    "CMD_DEL_COMMU_LEAGUEMEMBER",
    "CMD_END_COMMU_LEAGUE",
    "CMD_ENTRY_COMMU_LEAGUECELL",
    "CMD_GET_COMMU_COMPERANKING",
    "CMD_GET_COMMU_COMPERESULT",
    "CMD_GET_COMMU_GOALRANKING",
    "CMD_GET_COMMU_ASSISTRANKING",
    "CMD_REQWATCHL_COMMU_COMPEMEMBERLIST",
    "CMD_GET_COMMU_LEAGUE_MEMBER_COUNT",
    "CMD_REQWATCH_COMMU_LEAGUE_REMOVAL",
    // Rankings and match results (`crate::pes2011_commu_ranks`).
    "CMD_GET_COMMU_MEMBERRANKING",
    "CMD_GET_COMMU_TEAMRANKING",
    "CMD_GET_COMMU_MEMBERSRESULTS",
    "CMD_GET_COMMU_MEMBERSRESULTS_VS",
    "CMD_GET_COMMU_TEAMRESULTS",
    "CMD_GET_COMMU_TEAMRESULTS_VS",
    "CMD_SET_COMMU_MATCHINFO",
    // The board (`crate::pes2012_commu_topics`).
    "CMD_CREATE_COMMU_TOPIC",
    "CMD_GET_COMMU_TOPIC_LIST",
    "CMD_GET_COMMU_TOPIC_COMMENT",
    "CMD_ADD_COMMU_TOPIC_COMMENT",
    "CMD_DEL_COMMU_TOPIC_COMMENT",
    "CMD_DEL_COMMU_TOPIC",
    // The league team (`crate::pes2011_commu_team`).
    "CMD_SET_COMMU_TEAM",
    "CMD_GET_COMMU_TEAM",
    // Challenges and the versus boards (`crate::pes2011_commu_versus`).
    "CMD_SEARCH_COMMU_BYRANKING",
    "CMD_GET_COMMU_RANKING",
    "CMD_GET_COMMU_VERSUSCOMMU_HISTORY",
    "CMD_GET_COMMU_VERSUSRANKING",
    "CMD_GET_COMMU_VERSUSRESULTS",
    "CMD_GET_COMMU_VERSUSRESULTS_VS",
    "CMD_GET_COMMU_VERSUS_CURRENTCOMMURANK",
    "CMD_JOIN_COMMU_VERSUS",
    "CMD_LEAVE_COMMU_VERSUS",
    // The live challenge flow (`crate::pes2011_commu_challenge`).
    "CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST",
    "CMD_REQWATCHL_COMMU_MATCHLIST",
    "CMD_REQWATCHL_COMMU_PLAYABLEVERSUSMATCHLIST",
    "CMD_APPLY_COMMU_MATCH",
    "CMD_REPLY_COMMU_MATCH",
    "CMD_CANCEL_COMMU_MATCH",
    "CMD_APPLY_COMMU_VERSUSMATCH",
    "CMD_REPLY_COMMU_VERSUSMATCH",
    "CMD_CANCEL_COMMU_VERSUSMATCH",
];

const COMPE_2012: &[&str] = &[
    "CMD_JOIN_COMPLG",
    "CMD_LEAVE_COMPLG",
    "CMD_REQWATCH_COMPLG_PLAYERNUM",
    "CMD_GET_COMPLG_KIND_LIST",
    "CMD_GET_COMPLG_LIST",
    "CMD_GET_COMPLG_INFO",
    "CMD_GET_COMPLG_TEAM_DATA",
    "CMD_GET_COMPLG_MYENTRY_COMPEID",
    "CMD_GET_COMPLG_TOURNAMENT",
    "CMD_GET_COMPLG_PLAYOFF_MATCH",
    "CMD_GET_COMPLG_MATCH_START_TIME",
    "CMD_GET_COMPLG_PRE_RESULTS",
    "CMD_GET_COMPLG_TEAMRANKING",
    "CMD_GET_COMPLG_COMMENDATION_DATA",
    "CMD_GET_COMPLG_PLAYOFF_RESULTS",
    "CMD_GET_COMPLG_MYRESULTS",
    "CMD_REQWATCHL_COMPLG_MATCHLIST",
    "CMD_GET_COMPLG_TITLEHOLDER",
    "CMD_GET_COMPLG_GOALRANKING",
    "CMD_GET_COMPLG_ASSISTRANKING",
    "CMD_SET_COMPLG_TEAM",
];

/// Fields PES 2013 sends on a command that the earlier titles' clients do not,
/// and that the handlers never read (`compe_mode` only to tell a Master League
/// list from the current competitions, where its absence means the current
/// ones; the others not at all). A listed command may lack these and no others.
pub const UNREAD_2013_ONLY: &[(&str, &str)] = &[
    ("CMD_JOIN_COMPLG", "is_entry"),
    ("CMD_GET_COMPLG_KIND_LIST", "compe_mode"),
    ("CMD_GET_COMPLG_LIST", "compe_mode"),
    ("CMD_GET_COMPLG_TITLEHOLDER", "is_ml_compe"),
    ("CMD_GET_COMPLG_MATCH_START_TIME", "compe_id"),
    // PES 2011 asks for the player's own commendation and names no cup; the
    // handler takes an absent `compe_id` as the asker's.
    ("CMD_GET_COMPLG_COMMENDATION_DATA", "compe_id"),
];

/// The community commands PES 2010 to PES 2012 are served, or `None` for any
/// other title.
pub fn commu_commands(title: Title) -> Option<&'static [&'static str]> {
    match title {
        Title::Pes2010 => Some(COMMU_2010),
        Title::Pes2011 => Some(COMMU_2011),
        Title::Pes2012 => Some(COMMU_2012),
        _ => None,
    }
}

/// The competition-league commands PES 2010 to PES 2012 are served, or `None`
/// for any other title.
pub fn compe_commands(title: Title) -> Option<&'static [&'static str]> {
    match title {
        Title::Pes2010 => Some(COMPE_2010),
        Title::Pes2011 => Some(COMPE_2011),
        Title::Pes2012 => Some(COMPE_2012),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Commands a title sends that PES 2013 does not, served with the title's
    /// own records.
    const OWN: &[&str] = &[
        crate::pes2013_compe::PLAYOFF_MATCH_LEGACY,
        crate::pes2011_commu::MEMBER_LIST,
        "CMD_SEARCH_COMMU",
        crate::pes2013_commu_reads::WATCH_REMOVAL,
        crate::pes2013_commu_reads::MODE_COUNT,
        "CMD_JOIN_COMMU",
        "CMD_GET_COMMU_INDUCEMENT",
        "CMD_GET_COMMU_CARD",
    ];
    use crate::context::Context;
    use crate::envelope;
    use crate::pes2013_commu::Pes2013Commu;
    use crate::pes2013_compe::Pes2013Compe;
    use crate::service::ContextHandler;
    use pes_proto::KvMessage;
    use pes_world::ConnId;
    use std::collections::{BTreeMap, BTreeSet};

    const TITLES: [Title; 3] = [Title::Pes2010, Title::Pes2011, Title::Pes2012];

    type Keys = BTreeMap<String, BTreeMap<String, String>>;

    fn table(title: Title) -> Keys {
        let text = match title {
            Title::Pes2010 => include_str!("../../../corpus/pes2010/reference/message-table.txt"),
            Title::Pes2011 => include_str!("../../../corpus/pes2011/reference/message-table.txt"),
            _ => include_str!("../../../corpus/pes2012/reference/message-table.txt"),
        };
        let mut out: Keys = BTreeMap::new();
        for line in text.lines().filter(|l| l.starts_with("send ")) {
            let mut parts = line.split_whitespace().skip(1);
            let name = parts.next().unwrap().to_string();
            parts.next();
            let keys = out.entry(name).or_default();
            for kv in parts {
                let (k, shape) = kv.split_once(':').unwrap();
                if k != "client" && k != "svrtype" {
                    keys.insert(k.to_string(), shape.to_string());
                }
            }
        }
        out
    }

    fn schema2013() -> Keys {
        let text = include_str!("../../../corpus/pes2013/reference/command-schema.txt");
        let mut out: Keys = BTreeMap::new();
        let (mut cur, mut in_request) = (String::new(), false);
        for line in text.lines() {
            if line.starts_with("CMD_") {
                cur = line.trim().to_string();
                in_request = false;
            } else if line.trim() == "request:" {
                in_request = true;
                out.entry(cur.clone()).or_default();
            } else if line.trim().starts_with("reply") {
                in_request = false;
            } else if in_request && line.starts_with("        ") {
                let mut p = line.split_whitespace();
                if let (Some(k), Some(shape)) = (p.next(), p.next()) {
                    out.get_mut(&cur).unwrap().insert(k.into(), shape.into());
                }
            }
        }
        out
    }

    fn listed(title: Title) -> Vec<&'static str> {
        let mut all = commu_commands(title).unwrap().to_vec();
        all.extend(compe_commands(title).unwrap());
        all
    }

    fn request(title: Title, command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command);
        for (k, shape) in table(title).get(command).into_iter().flatten() {
            match shape.as_str() {
                "number" => {
                    m.set_num(k, 1);
                }
                "text" if k == "compe_list_kind" => {
                    m.set_text(k, "NOW_PLAY");
                }
                "text" => {
                    m.set_text(k, "x");
                }
                _ => {}
            }
        }
        // The team record is not in the scanned table; its keys are the ones
        // observed from PES 2011.
        if command == "CMD_SET_COMPLG_TEAM" {
            m.set_num("team_id", 1).set_text("team_name", "x");
        }
        m
    }

    #[test]
    fn a_listed_request_has_pes2013s_fields_bar_the_unread_ones() {
        let schema = schema2013();
        for title in TITLES {
            let sent = table(title);
            // A title's own commands are answered with its own records, not
            // PES 2013's, so there is no PES 2013 request to compare with.
            for command in listed(title).into_iter().filter(|c| {
                !OWN.contains(c)
                    && !crate::pes2011_commu_league::commands(title).contains(c)
                    && !crate::pes2011_commu_ranks::COMMANDS.contains(c)
                    && !crate::pes2011_commu_team::COMMANDS.contains(c)
                    && !crate::pes2011_commu_versus::all().any(|n| n == *c)
                    && !crate::pes2011_commu_challenge::all().any(|n| n == *c)
                    && !crate::pes2012_commu_topics::COMMANDS.contains(c)
            }) {
                let theirs = sent.get(command).cloned().unwrap_or_default();
                let ours = schema.get(command).cloned().unwrap_or_default();
                for (k, shape) in &theirs {
                    assert_eq!(ours.get(k), Some(shape), "{title:?} {command} {k}");
                }
                for k in ours.keys().filter(|k| !theirs.contains_key(k.as_str())) {
                    assert!(
                        UNREAD_2013_ONLY.contains(&(command, k.as_str())),
                        "{title:?} {command} lacks {k}"
                    );
                }
            }
        }
    }

    #[test]
    fn every_listed_command_is_one_the_handlers_have() {
        for title in TITLES {
            let commu = Pes2013Commu::enabled_for(title, Default::default());
            let compe = Pes2013Compe::enabled_for(title);
            for command in commu_commands(title).unwrap() {
                assert!(
                    OWN.contains(command)
                        || crate::pes2011_commu_league::commands(title).contains(command)
                        || crate::pes2011_commu_ranks::COMMANDS.contains(command)
                        || crate::pes2011_commu_team::COMMANDS.contains(command)
                        || crate::pes2011_commu_versus::all().any(|n| n == *command)
                        || crate::pes2011_commu_challenge::all().any(|n| n == *command)
                        || crate::pes2012_commu_topics::COMMANDS.contains(command)
                        || crate::pes2013_commu::COMMANDS.contains(command),
                    "{command}"
                );
                assert!(commu.commands().contains(command));
            }
            for command in compe_commands(title).unwrap() {
                assert!(
                    crate::pes2013_compe::COMMANDS.contains(command)
                        || crate::pes2013_compe::LEGACY_COMMANDS.contains(command),
                    "{command}"
                );
                assert!(compe.commands().contains(command));
            }
        }
    }

    #[test]
    fn every_listed_command_is_taken_with_a_reply_or_a_world_command() {
        let conn = ConnId(1);
        for title in TITLES {
            let commu = Pes2013Commu::enabled_for(title, Default::default());
            let compe = Pes2013Compe::enabled_for(title);
            for command in listed(title) {
                let req = request(title, command);
                let handler: &dyn ContextHandler =
                    if commu_commands(title).unwrap().contains(&command) {
                        &commu
                    } else {
                        &compe
                    };
                assert_eq!(handler.context(), Context::Lobby);
                let reply = handler.answer(&req);
                let world = handler.world_command(conn, &req);
                assert!(
                    reply.is_some() || world.is_some(),
                    "{title:?} {command} is taken by nobody"
                );
                if let Some(reply) = reply {
                    assert_eq!(reply.command(), Some(command), "{title:?}");
                    assert!(
                        reply.text(envelope::RESULT).is_some(),
                        "{title:?} {command}"
                    );
                }
            }
        }
    }

    /// PES 2012 asks about one `pid`, where PES 2013 sends a `plist`.
    #[test]
    fn pes2012_s_card_request_names_one_pid() {
        let commu = Pes2013Commu::enabled_for(Title::Pes2012, Default::default());
        let mut req = KvMessage::new();
        req.set_text(envelope::MSG, "CMD_GET_COMMU_CARD")
            .set_num("pid", 34);
        let command = commu.world_command(ConnId(1), &req).expect("routed");
        match command {
            pes_world::command::Command::DescribeGroupOf { profiles, .. } => {
                assert_eq!(profiles, vec![pes_world::ids::ProfileId(34)]);
            }
            _ => panic!("not a card lookup"),
        }
    }

    /// PES 2012 shows a recommendation for any `NOERR`, so with none to
    /// make the inducement is answered with the command's own error.
    #[test]
    fn pes2012_is_recommended_nothing() {
        let commu = Pes2013Commu::enabled_for(Title::Pes2012, Default::default());
        let command = "CMD_GET_COMMU_INDUCEMENT";
        let request = request(Title::Pes2012, command);
        let reply = commu.answer(&request).expect(command);
        assert_eq!(reply.text("result"), Some("ERR_COMMUNOTEXIST"));
        assert!(commu.world_command(ConnId(1), &request).is_none());
    }

    #[test]
    fn an_unlisted_command_is_left_alone() {
        let conn = ConnId(1);
        for title in TITLES {
            let commu = Pes2013Commu::enabled_for(title, Default::default());
            let compe = Pes2013Compe::enabled_for(title);
            let all: BTreeSet<&str> = crate::pes2013_commu::COMMANDS
                .iter()
                .chain(crate::pes2013_compe::COMMANDS)
                .copied()
                .collect();
            let listed: BTreeSet<&str> = listed(title).into_iter().collect();
            for command in all.difference(&listed) {
                let mut req = KvMessage::new();
                req.set_text(envelope::MSG, command);
                for handler in [&commu as &dyn ContextHandler, &compe] {
                    assert!(handler.answer(&req).is_none(), "{title:?} {command}");
                    assert!(
                        handler.world_command(conn, &req).is_none(),
                        "{title:?} {command}"
                    );
                }
            }
        }
    }

    #[test]
    fn another_title_gets_nothing() {
        assert!(commu_commands(Title::Pes6).is_none());
        let off = Pes2013Commu::enabled_for(Title::Pes6, Default::default());
        assert!(off.commands().is_empty());
        assert!(Pes2013Compe::enabled_for(Title::Pes2021)
            .commands()
            .is_empty());
    }
}
