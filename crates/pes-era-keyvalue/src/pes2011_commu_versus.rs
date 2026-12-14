//! The community match and community versus commands that need two members
//! in step, and the versus boards, for PES 2011 and PES 2012.
//!
//! READ (2026-10-19) from `pes2011.exe` and a dump of `pes2012.exe`, request
//! builders and reply parsers (slot tables, every key required). Answered here
//! in the client's shape with what this server has:
//!
//! | command | title | reply keys |
//! |---|---|---|
//! | `CMD_SEARCH_COMMU_BYRANKING` | both | as `CMD_SEARCH_COMMU`: PES 2011 `commu_num`, `total_found_num`, `mlist`; PES 2012 `commu_list_num`, `total_found_num`, `commu_list` |
//! | `CMD_GET_COMMU_RANKING` | 2012 | `rank_list_num` (at most 100), `rank_list` |
//! | `CMD_GET_COMMU_VERSUSCOMMU_HISTORY` | 2012 | `commu_list_num` (at most 20), `total_commu_num`, `commu_list` |
//! | `CMD_GET_COMMU_VERSUSRANKING` | 2012 | `list_num` (at most 100), `rank_list` |
//! | `CMD_GET_COMMU_VERSUSRESULTS`, `_VS` | 2012 | `data`, one short results record |
//! | `CMD_GET_COMMU_VERSUS_CURRENTCOMMURANK` | 2012 | `rank`, `rank_num` |
//! | `CMD_JOIN_COMMU_VERSUS`, `CMD_LEAVE_COMMU_VERSUS` | 2012 | `result` |
//!
//! # What this server answers
//!
//! CHOSEN. The boards are empty: no community has played a versus match.
//! Members play each other in the community's rooms, which is what feeds the
//! rankings and the league tables (`crate::pes2011_commu_ranks`,
//! `crate::pes2011_commu_league`). The challenge commands (`APPLY`, `REPLY`,
//! `CANCEL`, and the match lists) are `crate::pes2011_commu_challenge`'s.

use pes_proto::{KvMessage, Title};

use crate::envelope::{self, ResultCode};

pub const SEARCH_BY_RANKING: &str = "CMD_SEARCH_COMMU_BYRANKING";
pub const COMMU_RANKING: &str = "CMD_GET_COMMU_RANKING";
pub const HISTORY: &str = "CMD_GET_COMMU_VERSUSCOMMU_HISTORY";
pub const VERSUS_RANKING: &str = "CMD_GET_COMMU_VERSUSRANKING";
pub const VERSUS_RESULTS: &str = "CMD_GET_COMMU_VERSUSRESULTS";
pub const VERSUS_RESULTS_VS: &str = "CMD_GET_COMMU_VERSUSRESULTS_VS";
pub const CURRENT_RANK: &str = "CMD_GET_COMMU_VERSUS_CURRENTCOMMURANK";
pub const JOIN_VERSUS: &str = "CMD_JOIN_COMMU_VERSUS";
pub const LEAVE_VERSUS: &str = "CMD_LEAVE_COMMU_VERSUS";

const COMMANDS_2011: &[&str] = &[SEARCH_BY_RANKING];

const COMMANDS_2012: &[&str] = &[
    SEARCH_BY_RANKING,
    COMMU_RANKING,
    HISTORY,
    VERSUS_RANKING,
    VERSUS_RESULTS,
    VERSUS_RESULTS_VS,
    CURRENT_RANK,
    JOIN_VERSUS,
    LEAVE_VERSUS,
];

/// The commands `title` is served here.
pub fn commands(title: Title) -> &'static [&'static str] {
    match title {
        Title::Pes2011 => COMMANDS_2011,
        Title::Pes2012 => COMMANDS_2012,
        _ => &[],
    }
}

/// Every name served for either title, for the allow lists.
pub fn all() -> impl Iterator<Item = &'static str> {
    COMMANDS_2012.iter().chain(COMMANDS_2011).copied()
}

fn short_stats() -> KvMessage {
    let mut m = KvMessage::new();
    for key in [
        "match_count",
        "win_count",
        "lose_count",
        "draw_count",
        "win_average",
        "possession_average",
    ] {
        m.set_num(key, 0);
    }
    for key in ["score_get", "score_lost", "shot", "suffer_shot"] {
        let mut a = KvMessage::new();
        a.set_num("total_count", 0).set_num("average", 0);
        m.set_list(key, vec![a]);
    }
    m
}

/// The reply to one of the title's commands here, or `None` for any other.
pub fn answer(title: Title, request: &KvMessage) -> Option<KvMessage> {
    let command = request.command()?;
    if !commands(title).contains(&command) {
        return None;
    }
    let mut r = envelope::reply_to(request, ResultCode::NoErr);
    match command {
        SEARCH_BY_RANKING => {
            if title == Title::Pes2012 {
                r.set_num("commu_list_num", 0).set_num("total_found_num", 0);
                r.set_list("commu_list", Vec::new());
            } else {
                r.set_num("commu_num", 0).set_num("total_found_num", 0);
                r.set_list("mlist", Vec::new());
            }
        }
        COMMU_RANKING => {
            r.set_num("rank_list_num", 0);
            r.set_list("rank_list", Vec::new());
        }
        HISTORY => {
            r.set_num("commu_list_num", 0).set_num("total_commu_num", 0);
            r.set_list("commu_list", Vec::new());
        }
        VERSUS_RANKING => {
            r.set_num("list_num", 0);
            r.set_list("rank_list", Vec::new());
        }
        VERSUS_RESULTS | VERSUS_RESULTS_VS => {
            r.set_list("data", vec![short_stats()]);
        }
        CURRENT_RANK => {
            r.set_num("rank", 0).set_num("rank_num", 0);
        }
        // JOIN_VERSUS and LEAVE_VERSUS end in `result` alone.
        _ => {}
    }
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, 1)
            .set_text(envelope::MSG, command);
        m
    }

    #[test]
    fn each_board_is_empty_in_the_shape_its_parser_reads() {
        let r = answer(Title::Pes2012, &request(VERSUS_RESULTS)).unwrap();
        assert_eq!(r.list("data").unwrap()[0].num("match_count"), Some(0));
        let r = answer(Title::Pes2012, &request(SEARCH_BY_RANKING)).unwrap();
        assert_eq!(r.num("commu_list_num"), Some(0));
        let r = answer(Title::Pes2011, &request(SEARCH_BY_RANKING)).unwrap();
        assert_eq!(r.num("commu_num"), Some(0));
        assert!(r.list("mlist").is_some());
    }

    #[test]
    fn an_unsupported_title_is_left_alone() {
        assert!(answer(Title::Pes2011, &request(VERSUS_RANKING)).is_none());
        assert!(answer(Title::Pes2013, &request(SEARCH_BY_RANKING)).is_none());
    }
}
