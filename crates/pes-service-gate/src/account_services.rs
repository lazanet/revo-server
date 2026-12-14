//! The PES 2017 and PES 2021 HTTP commands that are neither a board nor a
//! match service: the present box, the Konami ID API, the store link, the
//! local relay list and the play data.
//!
//! Each is a command the client posts, form-encoded, to the URL the gate's
//! list gives for its kind (`crate::assets`), and reads back in its
//! generation's dialect. Every key and type below is READ from PES 2021's
//! schema (`corpus/pes2021/reference/command-schema.txt`) and every caller
//! named is READ from `PES2021.exe`: the client builds each command object by
//! name, and the function that names it is a state function of the screen or
//! task cited.
//!
//! | Kind | Commands | Sent on PC by |
//! |-|-|-|
//! | `RECV_MYCLUB_PRESENT` | `CMD_RECV_MYCLUB_PRESENT` | myClub's present box (`OnlineMyClubRecvPresent`, `0x1413d8a90`) |
//! | `KONAMIID_API` | see [`konami_id`] | the Online Settings menu, the eFootball point store, myClub's entry |
//! | `STORELINK` | `CMD_GET_STORELINK` | the top menu's store tile (`TaskStoreLink`, `0x141037540`, run by `TopModeSelectStoreLink`) |
//! | `LOCAL_GAMERELAY` | `CMD_SET_LOCAL_GAMERELAY_LIST` | entering online (`OnlineSettingInit`) and a Matchday's details (`OnlineMatchdayProcGetCompeDetail`) |
//! | `PLAYDATA_MATCH` | `CMD_SET_PLAYDATA_MATCH` | before and after a match (`CmnUpdatePreMatch`, `ProcessMatchEnd`, `MatchResultRematchMenu`) |

use pes_proto::kv::{KvMessage, KvValue};

/// Answers a MyClub command: message id and fields in, reply out.
pub type MyClubAnswer =
    std::sync::Arc<dyn Fn(&str, &[(String, String)]) -> Option<KvMessage> + Send + Sync>;

/// The client's yes and no (`crate::rankings`).
const YES: &str = "YES";
const NO: &str = "NO";

/// What these commands read from the server's state. Each is a callback for
/// the reason `crate::assets::AvatarSource` is: the state lives elsewhere.
#[derive(Clone, Default)]
pub struct AccountState {
    /// The eFootball points a player (`pid`) holds. `None` answers 0.
    pub efootball_points: Option<std::sync::Arc<dyn Fn(i64) -> i64 + Send + Sync>>,
    /// The myClub economy's own HTTP commands: given `msgid` and the form
    /// fields, the reply's fields beyond `msgid` and `rqid` (`result` among
    /// them), or `None` for a command it does not answer. `None`, or a
    /// command it leaves, gets the answers below.
    pub myclub: Option<MyClubAnswer>,
    /// The myClub economy hosts an eFootball point exchange with at least
    /// one product, so the blockade is lifted (see [`konami_id`]).
    pub efp_store_open: bool,
    /// The same question asked at the time of the request, for a store whose
    /// products an operator can add or switch off under a running server.
    /// When set it wins over [`Self::efp_store_open`].
    pub efp_store_open_now: Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>,
}

/// The kinds answered here, by the path this server gives each.
pub fn kind_of(path: &str) -> Option<&'static str> {
    Some(match path {
        "/myclub/present/receive" => "RECV_MYCLUB_PRESENT",
        "/konamiid/api" => "KONAMIID_API",
        "/store/link" => "STORELINK",
        "/gamerelay/local" => "LOCAL_GAMERELAY",
        "/playdata/match" => "PLAYDATA_MATCH",
        _ => return None,
    })
}

fn field<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// Answer one command of `kind`.
pub fn answer(kind: &str, fields: &[(String, String)], state: &AccountState) -> KvMessage {
    let default_msgid = match kind {
        "RECV_MYCLUB_PRESENT" => "CMD_RECV_MYCLUB_PRESENT",
        "STORELINK" => "CMD_GET_STORELINK",
        "LOCAL_GAMERELAY" => "CMD_SET_LOCAL_GAMERELAY_LIST",
        "PLAYDATA_MATCH" => "CMD_SET_PLAYDATA_MATCH",
        _ => "CMD_GET_KONAMIID_FUNCTIONAL_BLOCKADE",
    };
    let msgid = field(fields, "msgid").unwrap_or(default_msgid);
    let mut reply = KvMessage::new();
    reply
        .set_text("msgid", msgid)
        .set_num(
            "rqid",
            field(fields, "rqid")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
        )
        .set_text("result", "NOERR");
    if let Some(answered) = state.myclub.as_ref().and_then(|f| f(msgid, fields)) {
        copy_into(&answered, &mut reply);
        return reply;
    }
    match kind {
        // Without the myClub economy the box is empty: nothing puts a present
        // in it, so `CMD_GET_MYCLUB_PRESENTLIST` lists none and a receive, of
        // one present or `is_all`, receives nothing. One element per present
        // received is the reply's shape (`receive_result_list[{item, result}]`,
        // decoder `0x141cefe10`); with none, the list is empty and its count
        // zero. With the economy, [`AccountState::myclub`] answers it.
        "RECV_MYCLUB_PRESENT" => {
            reply
                .set_list("receive_result_list", Vec::new())
                .set_num("receive_result_list_num", 0);
        }
        "KONAMIID_API" => konami_id(msgid, fields, state, &mut reply),
        // CHOSEN: an empty `storelinkinfo`. The task reads only `result`
        // before it opens the platform's own store (READ, `0x141037540`:
        // state 5 tests the command's failure flag, state 6 opens the store
        // from the task's own fields), and shows its `StorelinkCheck` error
        // for a failure or for a URL list with no `STORELINK` entry.
        "STORELINK" => {
            reply.set_text("storelinkinfo", "");
        }
        // Both read `result` alone (schema). Nothing reads the relay ports or
        // the play data back, so nothing is kept.
        _ => {}
    }
    reply
}

fn copy_into(from: &KvMessage, to: &mut KvMessage) {
    for (key, value) in from.iter() {
        match value {
            KvValue::Number(n) => to.set_num(key, *n),
            KvValue::Text(t) => to.set_text(key, t),
            KvValue::Bool(b) => to.set_bool(key, *b),
            KvValue::List(l) => to.set_list(key, l.clone()),
            KvValue::Record(r) => to.set_record(key, r.clone()),
            KvValue::Array(a) => to.set_array(key, a.clone()),
        };
    }
}

/// `KONAMIID_API`: the Konami ID link and the eFootball point balance.
///
/// This server has no Konami ID service, and the client has its own state for
/// that: a functional blockade. Its reply's two flags, at `+0x198`
/// (`is_blocked`) and `+0x199` (`is_e_football_point_blocked`; the order of the
/// two is INFERRED from the decoder's), are read in three places (READ):
///
/// - the Online Settings menu (`OnlineSettingsSubMenu`, `0x140ac1830`) drops
///   its Konami ID entry when the command fails or `is_blocked` is set;
/// - the cooperation check (`OnlineCheckKonamiIdCooperation`, `0x1413a1650`)
///   leaves by `failed_onsetting` or `cooperation_no_store` when `is_blocked`
///   is set, before it asks `CMD_GET_IS_KONAMIID_COOPERATION`;
/// - myClub's store (`MenuOnlineMyClubStoreTypeSelect`, `0x140d2e850`)
///   disables its eFootball point category when either is set.
///
/// CHOSEN: both set, unless [`AccountState::efp_store_open`]: then both are
/// clear, because the store category is disabled when either is set (READ),
/// and the exchange (`CMD_EXCHANGE_E_FOOTBALL_POINT`) is answered by
/// [`AccountState::myclub`]. Clearing `is_blocked` also shows Online
/// Settings' Konami ID entry, whose cooperation check then finds no link and
/// whose link URL is refused below. The remaining commands are answered
/// consistently: not linked, and the link (and, without the economy, the
/// exchange) refused with `ERR_KONAMIID_MAINTENANCE`, the error the client's
/// command error table pairs with every one of them (READ, the table at
/// `0x1428ac4d0` and on).
fn konami_id(
    msgid: &str,
    fields: &[(String, String)],
    state: &AccountState,
    reply: &mut KvMessage,
) {
    match msgid {
        "CMD_GET_KONAMIID_FUNCTIONAL_BLOCKADE" => {
            let open = state
                .efp_store_open_now
                .as_ref()
                .map_or(state.efp_store_open, |now| now());
            let blocked = if open { NO } else { YES };
            reply
                .set_text("is_blocked", blocked)
                .set_text("is_e_football_point_blocked", blocked);
        }
        "CMD_GET_IS_KONAMIID_COOPERATION" => {
            reply
                .set_text("is_cooperation", NO)
                .set_text("is_reagree", NO)
                .set_text("reagree_url", "")
                .set_num("qr_expiration_date", 0);
        }
        // The balance the myClub economy keeps; earned from matches.
        "CMD_GET_E_FOOTBALL_POINT" => {
            let pid = field(fields, "pid").and_then(|v| v.parse::<i64>().ok());
            let points = pid
                .zip(state.efootball_points.as_ref())
                .map_or(0, |(pid, f)| f(pid));
            reply.set_num("e_football_point_num", points);
        }
        // Nothing has expired: no point is ever taken back.
        "CMD_GET_EFP_MOST_RECENTLY_EXPIRED_POINTS" => {
            reply
                .set_text("is_show_dialog", NO)
                .set_list("expired_point_list", Vec::new())
                .set_num("expired_point_list_num", 0);
        }
        // PES 2018 and later (READ, 2018 image): the account commands run
        // from the Online Settings script as KONAMIID_API requests, carrying
        // `steam_id`, `platform`, `region` plus `konamiid` and `password`
        // (login), `country`, `language`, `birthday_ymd` and `email_addr`
        // (create), or `email_addr` (password reminder). Each reads `result`
        // and `msgid` and its error table includes `ERR_KONAMIID_MAINTENANCE`.
        // The entry that starts them is hidden while the blockade is set; a
        // client that reaches them anyway gets the same refusal as the link.
        "CMD_GET_KONAMIID_LINK_URL"
        | "CMD_EXCHANGE_E_FOOTBALL_POINT"
        | "CMD_LOGIN_KONAMIID"
        | "CMD_SET_KONAMIID_CREATE"
        | "CMD_SET_KONAMIID_PASSWORD_REMINDER" => {
            reply.set_text("result", "ERR_KONAMIID_MAINTENANCE");
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn the_konami_id_api_answers_blocked_and_the_balance_held() {
        let state = AccountState {
            efootball_points: Some(std::sync::Arc::new(|pid| if pid == 7 { 120 } else { 0 })),
            ..Default::default()
        };
        let ask = |msgid: &str| {
            answer(
                "KONAMIID_API",
                &fields(&[("msgid", msgid), ("rqid", "4"), ("pid", "7")]),
                &state,
            )
        };
        let blockade = ask("CMD_GET_KONAMIID_FUNCTIONAL_BLOCKADE");
        assert_eq!(blockade.text("result"), Some("NOERR"));
        assert_eq!(blockade.num("rqid"), Some(4));
        assert_eq!(blockade.text("is_blocked"), Some("YES"));
        assert_eq!(blockade.text("is_e_football_point_blocked"), Some("YES"));
        assert_eq!(
            ask("CMD_GET_E_FOOTBALL_POINT").num("e_football_point_num"),
            Some(120)
        );
        assert_eq!(
            ask("CMD_GET_IS_KONAMIID_COOPERATION").text("is_cooperation"),
            Some("NO")
        );
        let expired = ask("CMD_GET_EFP_MOST_RECENTLY_EXPIRED_POINTS");
        assert_eq!(expired.text("is_show_dialog"), Some("NO"));
        assert_eq!(expired.num("expired_point_list_num"), Some(0));
        for refused in ["CMD_EXCHANGE_E_FOOTBALL_POINT", "CMD_GET_KONAMIID_LINK_URL"] {
            assert_eq!(
                ask(refused).text("result"),
                Some("ERR_KONAMIID_MAINTENANCE"),
                "{refused}"
            );
        }
        // No balance source: zero.
        let none = answer(
            "KONAMIID_API",
            &fields(&[("msgid", "CMD_GET_E_FOOTBALL_POINT"), ("pid", "7")]),
            &AccountState::default(),
        );
        assert_eq!(none.num("e_football_point_num"), Some(0));
    }

    #[test]
    fn the_blockade_follows_the_store_as_it_stands() {
        let open = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = open.clone();
        let state = AccountState {
            efp_store_open: true,
            efp_store_open_now: Some(std::sync::Arc::new(move || {
                flag.load(std::sync::atomic::Ordering::Relaxed)
            })),
            ..Default::default()
        };
        let ask = || {
            answer(
                "KONAMIID_API",
                &fields(&[
                    ("msgid", "CMD_GET_KONAMIID_FUNCTIONAL_BLOCKADE"),
                    ("rqid", "4"),
                    ("pid", "7"),
                ]),
                &state,
            )
        };
        assert_eq!(ask().text("is_e_football_point_blocked"), Some("YES"));
        open.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(ask().text("is_e_football_point_blocked"), Some("NO"));
    }

    #[test]
    fn an_open_exchange_lifts_the_blockade_and_the_economy_answers_it() {
        let state = AccountState {
            efp_store_open: true,
            myclub: Some(std::sync::Arc::new(
                |msgid: &str, _: &[(String, String)]| {
                    (msgid == "CMD_EXCHANGE_E_FOOTBALL_POINT").then(|| {
                        let mut m = KvMessage::new();
                        m.set_text("result", "NOERR")
                            .set_num("e_football_point_num", 40);
                        m
                    })
                },
            )),
            ..Default::default()
        };
        let ask = |msgid: &str| {
            answer(
                "KONAMIID_API",
                &fields(&[("msgid", msgid), ("rqid", "4"), ("pid", "7")]),
                &state,
            )
        };
        let blockade = ask("CMD_GET_KONAMIID_FUNCTIONAL_BLOCKADE");
        assert_eq!(
            (
                blockade.text("is_blocked"),
                blockade.text("is_e_football_point_blocked")
            ),
            (Some("NO"), Some("NO"))
        );
        let exchange = ask("CMD_EXCHANGE_E_FOOTBALL_POINT");
        assert_eq!(
            (
                exchange.text("result"),
                exchange.num("e_football_point_num")
            ),
            (Some("NOERR"), Some(40))
        );
        assert_eq!(exchange.num("rqid"), Some(4));
        assert_eq!(
            ask("CMD_GET_KONAMIID_LINK_URL").text("result"),
            Some("ERR_KONAMIID_MAINTENANCE")
        );
        for account in [
            "CMD_LOGIN_KONAMIID",
            "CMD_SET_KONAMIID_CREATE",
            "CMD_SET_KONAMIID_PASSWORD_REMINDER",
        ] {
            assert_eq!(
                ask(account).text("result"),
                Some("ERR_KONAMIID_MAINTENANCE"),
                "{account}"
            );
        }
    }

    #[test]
    fn the_present_box_receives_nothing_and_the_rest_acknowledge() {
        let state = AccountState::default();
        let present = answer("RECV_MYCLUB_PRESENT", &fields(&[("is_all", "YES")]), &state);
        assert_eq!(present.text("msgid"), Some("CMD_RECV_MYCLUB_PRESENT"));
        assert_eq!(present.list("receive_result_list").map(<[_]>::len), Some(0));
        assert_eq!(present.num("receive_result_list_num"), Some(0));
        assert_eq!(
            answer("STORELINK", &[], &state).text("storelinkinfo"),
            Some("")
        );
        for kind in ["LOCAL_GAMERELAY", "PLAYDATA_MATCH"] {
            assert_eq!(
                answer(kind, &[], &state).text("result"),
                Some("NOERR"),
                "{kind}"
            );
        }
    }

    #[test]
    fn every_path_names_its_kind() {
        for (path, kind) in [
            ("/myclub/present/receive", "RECV_MYCLUB_PRESENT"),
            ("/konamiid/api", "KONAMIID_API"),
            ("/store/link", "STORELINK"),
            ("/gamerelay/local", "LOCAL_GAMERELAY"),
            ("/playdata/match", "PLAYDATA_MATCH"),
        ] {
            assert_eq!(kind_of(path), Some(kind));
        }
        assert_eq!(kind_of("/gamerelay"), None);
    }
}
