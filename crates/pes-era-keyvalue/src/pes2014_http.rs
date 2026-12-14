//! The documents PES 2014 fetches over HTTP: the player ranking, the Master
//! League ranking and the market's player ranking, in the JSON the client's
//! reply decoders read.
//!
//! # Which kinds the client fetches
//!
//! READ: the client's command table gives each HTTP command a default URL
//! kind (`urltype`): `CMD_GET_RANKING` is `RANK`, `CMD_GET_RANKING_BYID_CLIENT`
//! `RANK_BYID`, `CMD_GET_ML_RANKING` `ML_RANKING`,
//! `CMD_GET_ML_RANKING_BYID_CLIENT` `ML_RANKING_BYID`,
//! `CMD_GET_ML_RANKING_PLAYER` `ML_RANKING_PLAYER`, `CMD_GET_ML_PLAYERPARAMSIZE`
//! `ML_MARKET_PLAYER_PARAM_SIZE`, `CMD_GET_AVATAR_HTTP` `AVATAR` and
//! `CMD_GET_DLC_FILELIST` `FLOW`. The client takes the address of each from
//! the URL list the gate hands out ([`crate::gateinfo::pes2014_urls`]), so a
//! kind the list lacks fails that command inside the client.
//!
//! # The replies
//!
//! READ, from the generated decoders (each looks a key up in the reply
//! document and tests its type before reading it):
//!
//! ```text
//! RANK, RANK_BYID:   result, date, total_rank_num,
//!                    rank_list: [ { pid, name, xuid, rank,
//!                                   match_record: { win_count, draw_count, lose_count,
//!                                                   win_s_max, rating },
//!                                   npid (console only, left out) } ]
//! ML_RANKING, ML_RANKING_BYID:
//!                    result, date, rank_list_num, total_rank_num,
//!                    rank_list: [ { pid, xuid, rank, team_name, base_team_id, name,
//!                                   ml_skill_level, ml_rating, con_win,
//!                                   match_rec: { win_num, lose_num, draw_num } } ]
//! ML_RANKING_PLAYER: result, date, rank_list_num,
//!                    rank_list: [ { gameplayer_id, rank, owner_num } ]
//! ML_MARKET_PLAYER_PARAM_SIZE: result, file_size, uncompressed_file_size
//! ```
//!
//! CHOSEN: the player board pages from `start_index` counted from 0, as the
//! World's own paging does, at the World's page maximum, and a `RANK_BYID`
//! request gets the page holding the player its `pid` names. The Master League
//! boards are PES 2013's ([`crate::pes2013_ml`]), ordered by `rankall_kind`
//! (win count, matches played, team power, otherwise points). The market's
//! player ranking is ordered by how many clubs hold each player and ignores
//! the `league` and `position` it is asked for. `xuid` is 0.

use pes_proto::{KvMessage, Title};
use pes_world::ids::wire_pid;
use pes_world::records::RankEntry;
use pes_world::world::MAX_RANKING_PAGE;

use crate::envelope::{self, ResultCode};
use crate::pes2013_ml::{Club, PES2014_CLUB_KEY};
use crate::player_settings::PlayerSettings;

/// Where these documents are served.
pub const PREFIX: &str = "/pes2014/";
pub const RANK_PATH: &str = "/pes2014/rank";
pub const RANK_BYID_PATH: &str = "/pes2014/rank_byid";
pub const ML_RANKING_PATH: &str = "/pes2014/ml/ranking";
pub const ML_RANKING_BYID_PATH: &str = "/pes2014/ml/ranking_byid";
pub const ML_RANKING_PLAYER_PATH: &str = "/pes2014/ml/ranking_player";
pub const ML_PLAYERPARAMSIZE_PATH: &str = "/pes2014/ml/playerparamsize";

/// Rows of the market's player ranking. CHOSEN.
pub const MARKET_RANKING_LEN: usize = 20;

/// The player board: `players` best first and ranked from 1, as the World
/// keeps them.
fn player_board(
    command: &str,
    around: bool,
    players: &[RankEntry],
    form: &[(String, String)],
    now: i64,
) -> KvMessage {
    let field = |k: &str| form.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let num = |k: &str| field(k).and_then(|v| v.trim().parse::<i64>().ok());
    let count = MAX_RANKING_PAGE as usize;
    let from = if around {
        let at = num("pid").and_then(|pid| {
            players
                .iter()
                .position(|e| wire_pid(e.profile.get()) == pid)
        });
        at.map_or(0, |i| i / count * count)
    } else {
        num("start_index").map_or(0, |n| n.max(0) as usize)
    };
    let rows = players
        .iter()
        .skip(from)
        .take(count)
        .map(|e| {
            let mut record = KvMessage::new();
            record
                .set_num("win_count", i64::from(e.stats.won))
                .set_num("draw_count", i64::from(e.stats.drawn))
                .set_num("lose_count", i64::from(e.stats.lost))
                .set_num("win_s_max", i64::from(e.stats.best_win_streak))
                .set_num("rating", i64::from(e.stats.current_rating()));
            let mut row = KvMessage::new();
            row.set_num("pid", wire_pid(e.profile.get()))
                .set_text("name", &e.name)
                .set_num("xuid", 0)
                .set_num("rank", i64::from(e.rank))
                .set_record("match_record", record);
            row
        })
        .collect();
    let mut reply = KvMessage::new();
    reply
        .set_text(envelope::MSG, command)
        .set_text(envelope::RESULT, ResultCode::NoErr.as_str())
        .set_num("date", now)
        .set_list("rank_list", rows)
        .set_num("total_rank_num", players.len() as i64);
    reply
}

/// The market's player ranking: how many clubs hold each player.
fn player_ranking(store: &PlayerSettings, now: i64) -> KvMessage {
    let clubs: Vec<Club> = store
        .records(PES2014_CLUB_KEY)
        .iter()
        .map(|(_, f)| Club::from_fields(f))
        .collect();
    let mut owners: std::collections::BTreeMap<i64, i64> = Default::default();
    for club in &clubs {
        for p in &club.squad {
            *owners.entry(p.gameplayer_id).or_default() += 1;
        }
    }
    let mut ordered: Vec<(i64, i64)> = owners.into_iter().collect();
    ordered.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let rows: Vec<KvMessage> = ordered
        .iter()
        .take(MARKET_RANKING_LEN)
        .map(|(id, n)| {
            let rank = 1 + ordered.iter().filter(|(_, m)| m > n).count() as i64;
            let mut e = KvMessage::new();
            e.set_num("gameplayer_id", *id)
                .set_num("rank", rank)
                .set_num("owner_num", *n);
            e
        })
        .collect();
    let mut reply = KvMessage::new();
    reply
        .set_text(envelope::MSG, "CMD_GET_ML_RANKING_PLAYER")
        .set_text(envelope::RESULT, ResultCode::NoErr.as_str())
        .set_num("date", now)
        .set_num("rank_list_num", rows.len() as i64)
        .set_list("rank_list", rows);
    reply
}

/// The JSON document for one of the paths above, or `None` for any other.
/// `players` is every ranked PES 2014 player, best first.
pub fn document(
    store: &PlayerSettings,
    players: &[RankEntry],
    path: &str,
    form: &[(String, String)],
    now: i64,
) -> Option<String> {
    let field = |k: &str| form.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let mut reply = match path {
        RANK_PATH => player_board("CMD_GET_RANKING", false, players, form, now),
        RANK_BYID_PATH => player_board("CMD_GET_RANKING_BYID_CLIENT", true, players, form, now),
        ML_RANKING_PATH | ML_RANKING_BYID_PATH => {
            let command = if path == ML_RANKING_PATH {
                "CMD_GET_ML_RANKING"
            } else {
                "CMD_GET_ML_RANKING_BYID"
            };
            let me = field("pid").and_then(|v| v.trim().parse::<i64>().ok());
            let mut reply = KvMessage::new();
            reply.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
            crate::pes2013_ml::ml_document(store, Title::Pes2014, command, me, &field, &mut reply);
            reply.set_text(
                envelope::MSG,
                if path == ML_RANKING_PATH {
                    "CMD_GET_ML_RANKING"
                } else {
                    "CMD_GET_ML_RANKING_BYID_CLIENT"
                },
            );
            reply
        }
        ML_RANKING_PLAYER_PATH => player_ranking(store, now),
        ML_PLAYERPARAMSIZE_PATH => {
            // 0 and 0 without the install's player table: the client ends the
            // download with no list, which beats listing ids it lacks.
            let (size, full) = crate::ml_player_params::file(Title::Pes2014)
                .map_or((0, 0), |f| (f.file_size(), f.uncompressed));
            let mut reply = KvMessage::new();
            reply
                .set_text(envelope::MSG, "CMD_GET_ML_PLAYERPARAMSIZE")
                .set_text(envelope::RESULT, ResultCode::NoErr.as_str())
                .set_num("file_size", size as i64)
                .set_num("uncompressed_file_size", full as i64);
            reply
        }
        _ => return None,
    };
    if let Some(rqid) = field("rqid").and_then(|v| v.trim().parse::<i64>().ok()) {
        reply.set_num(envelope::RQID, rqid);
    }
    let out = crate::pes2018_reply::conform_for(Title::Pes2014, &reply);
    // The reply document names its command `msgid`; `msg` is this server's
    // internal spelling and is written first or not at all, so the first
    // match is the key itself.
    let json = String::from_utf8_lossy(&pes_proto::kv_json::encode(&out)).into_owned();
    Some(json.replacen("\"msg\":", "\"msgid\":", 1))
}
