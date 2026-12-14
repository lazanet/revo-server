//! PES 2014's account family through the chain a PES 2014 listener serves:
//! login, the session limits, the server environment, the player list and
//! card, the profile, and the settings a player keeps (game plans, avatar,
//! Konami ID).
//!
//! Field lists are READ from the client's generated codecs (the schema, enforced
//! by `pes2014_net`). Values are INFERRED from the sibling whose handler is
//! reused, as the module notes of the handlers say.

mod pes2014_net;

use pes2014_net::*;
use pes_world::ConnId;

#[test]
fn login_is_answered_and_the_session_carries_the_limits_the_client_reads() {
    let mut net = Net::new();
    let (login, session) = net.connect_with_replies(ConnId(11_001), 101 + 11_000, "alice");
    assert_eq!(login.text("result"), Some("NOERR"));
    assert_eq!(login.num("rqid"), Some(1));
    // READ as text: a number there would fail the decoder's type test.
    assert_eq!(login.text("first_login"), Some("NO"));
    assert_eq!(session.text("result"), Some("NOERR"));
    assert_eq!(session.num("rqid"), Some(2));
    // The 2010-2013 field list, as 2014's decoder reads it.
    assert!(session.num("useable_team_size").is_some_and(|n| n > 0));
    assert!(session
        .array("useable_team_id")
        .is_some_and(|ids| !ids.is_empty()));
    assert_eq!(session.text("chat_probi"), Some("YES"));
    assert!(session.num("green_ping").is_some());
    assert!(session.num("p2ptimeout").is_some());
    assert!(session.num("delay_frame_2players").is_some());
    // PES 2017's session key is not a field of this decoder.
    assert!(session.get("key").is_none());
}

#[test]
fn the_server_environment_is_the_2013_field_list() {
    let (mut net, [a, _, _], _) = three(12_000);
    net.send(a, request("CMD_GET_SERVER_ENV", 5));
    let got = net.take(a);
    let env = one(&got, "CMD_GET_SERVER_ENV");
    assert_eq!(env.num("rqid"), Some(5));
    for field in [
        "commu_member_limited_max_num",
        "commu_topic_limited_max_num",
        "normalend_all_rate_level",
        "normalend_10_rate_level",
        "ntl_allow_rtt_peak",
        "ntl_allow_rtt_avg",
    ] {
        assert!(env.num(field).is_some(), "{field}");
    }
    assert!(env.text("manner_warning_at_login").is_some());
    // 2017's thresholds are not this decoder's.
    assert!(env.get("max_division").is_none());
}

#[test]
fn a_created_player_is_listed_and_has_a_card() {
    let (mut net, [a, _, _], [pid_a, _, _]) = three(13_000);
    let mut create = request("CMD_CREATE_PLAYER", 6);
    create.set_text("name", "alice");
    net.send(a, create);
    assert_eq!(
        one(&net.take(a), "CMD_CREATE_PLAYER").text("result"),
        Some("NOERR")
    );
    net.send(a, request("CMD_GET_PLAYERLIST", 7));
    let got = net.take(a);
    let list = one(&got, "CMD_GET_PLAYERLIST");
    assert_eq!(list.num("player_count"), Some(1));
    let data = list.record("player_data").expect("the 2017 record form");
    assert_eq!(data.text("name"), Some("alice"));

    let mut info = request("CMD_GET_PLAYERINFO", 8);
    info.set_num("pid", pid_a);
    net.send(a, info);
    let got = net.take(a);
    let card = one(&got, "CMD_GET_PLAYERINFO");
    assert_eq!(card.text("result"), Some("NOERR"));
    assert_eq!(card.text("name"), Some("alice"));
    // The 2010-2013 card: counters as numbers, the booleans as YES/NO text.
    for field in [
        "match_num",
        "win_num",
        "lose_num",
        "draw_num",
        "goal",
        "rating",
    ] {
        assert!(card.num(field).is_some(), "{field}");
    }
    assert!(card.text("is_login").is_some());
    // PES 2017's nested records are not this decoder's.
    assert!(card.get("rankmatch_stats").is_none());
}

#[test]
fn the_profile_is_saved_and_shown_on_the_card() {
    let (mut net, [a, _, _], [pid_a, _, _]) = three(14_000);
    let mut set = request("CMD_SET_PLAYERPROFILE", 9);
    set.set_text("intro", "hello there")
        .set_num("birthmonth", 4)
        .set_num("birthday", 5);
    net.send(a, set);
    assert_eq!(
        one(&net.take(a), "CMD_SET_PLAYERPROFILE").text("result"),
        Some("NOERR")
    );
    let mut info = request("CMD_GET_PLAYERINFO", 10);
    info.set_num("pid", pid_a);
    net.send(a, info);
    let got = net.take(a);
    assert_eq!(
        one(&got, "CMD_GET_PLAYERINFO").text("intro"),
        Some("hello there")
    );
}

#[test]
fn the_birth_date_country_and_area_are_kept_and_come_back_on_the_card() {
    let (mut net, [a, b, _], [pid_a, _, _]) = three(14_500);
    let mut set = request("CMD_SET_PLAYERPROFILE", 9);
    set.set_text("intro", "hi")
        .set_num("birthmonth", 4)
        .set_num("birthday", 17)
        .set_num("country", 21)
        .set_num("area", 3)
        .set_num("nickname_id", 5);
    net.send(a, set);
    net.take(a);
    // Another player reads the card.
    let mut info = request("CMD_GET_PLAYERINFO", 10);
    info.set_num("pid", pid_a);
    net.send(b, info);
    let got = net.take(b);
    let card = one(&got, "CMD_GET_PLAYERINFO");
    assert_eq!(card.text("intro"), Some("hi"));
    assert_eq!(card.num("birthmonth"), Some(4));
    assert_eq!(card.num("birthday"), Some(17));
    assert_eq!(card.num("country"), Some(21));
    assert_eq!(card.num("area"), Some(3));
}

#[test]
fn a_game_plan_is_kept_per_mode_and_a_missing_one_is_not_found() {
    let (mut net, [a, _, _], [pid_a, _, _]) = three(15_000);
    let mut ask = request("CMD_GET_GAMEPLAN", 20);
    ask.set_num("pid", pid_a).set_text("mode", "ML");
    net.send(a, ask.clone());
    let got = net.take(a);
    assert_eq!(
        one(&got, "CMD_GET_GAMEPLAN").text("result"),
        Some("ERR_DATANOTFOUND")
    );
    let mut save = request("CMD_SET_GAMEPLAN", 21);
    save.set_num("pid", pid_a)
        .set_text("mode", "ML")
        .set_num("gameplan_data_size", 4)
        .set_text("gameplan_data", "abcd");
    net.send(a, save);
    assert_eq!(
        one(&net.take(a), "CMD_SET_GAMEPLAN").text("result"),
        Some("NOERR")
    );
    net.send(a, ask);
    let got = net.take(a);
    let plan = one(&got, "CMD_GET_GAMEPLAN");
    assert_eq!(plan.text("result"), Some("NOERR"));
    assert_eq!(
        (plan.num("gameplan_data_size"), plan.text("gameplan_data")),
        (Some(4), Some("abcd"))
    );

    // The Master League plan is per league.
    let mut save = request("CMD_SET_ML_GAMEPLAN", 22);
    save.set_num("pid", pid_a)
        .set_num("league", 2)
        .set_num("gameplan_data_size", 3)
        .set_text("gameplan_data", "xyz");
    net.send(a, save);
    net.take(a);
    let mut ask = request("CMD_GET_ML_GAMEPLAN", 23);
    ask.set_num("pid", pid_a).set_num("league", 2);
    net.send(a, ask);
    let got = net.take(a);
    assert_eq!(
        one(&got, "CMD_GET_ML_GAMEPLAN").text("gameplan_data"),
        Some("xyz")
    );
}

#[test]
fn the_avatar_comes_back_as_uploaded() {
    let (mut net, [a, b, _], [pid_a, _, _]) = three(16_000);
    let mut ask = request("CMD_GET_AVATAR", 30);
    ask.set_num("pid", pid_a);
    net.send(b, ask.clone());
    let got = net.take(b);
    assert_eq!(one(&got, "CMD_GET_AVATAR").num("avatar_data_size"), Some(0));
    let mut save = request("CMD_SET_AVATAR", 31);
    save.set_num("pid", pid_a)
        .set_num("avatar_data_size", 6)
        .set_text("avatar_data", "deadbe")
        .set_text("avatar_md5", "00");
    net.send(a, save);
    net.take(a);
    net.send(b, ask);
    let got = net.take(b);
    let avatar = one(&got, "CMD_GET_AVATAR");
    assert_eq!(
        (avatar.num("avatar_data_size"), avatar.text("avatar_data")),
        (Some(6), Some("deadbe"))
    );
}

#[test]
fn the_konami_id_is_kept_and_handed_back() {
    let (mut net, [a, _, _], _) = three(17_000);
    // A name in the image with no codec class: PES 2013's pair, answered the
    // same way (INFERRED), so these go out without the schema check.
    let mut ask = request("CMD_GET_KONAMIID", 40);
    net.send_unaudited(a, ask.clone());
    let got = net.take(a);
    let empty = one(&got, "CMD_GET_KONAMIID");
    assert_eq!(empty.text("result"), Some("NOERR"));
    assert!(empty.get("konamiid").is_none());
    let mut set = request("CMD_SET_KONAMIID", 41);
    set.set_text("konamiid", "abc123")
        .set_text("konamiid_password", "pw");
    net.send_unaudited(a, set);
    assert_eq!(
        one(&net.take(a), "CMD_SET_KONAMIID").text("result"),
        Some("NOERR")
    );
    ask.set_num("rqid", 42);
    net.send_unaudited(a, ask);
    let got = net.take(a);
    assert_eq!(
        one(&got, "CMD_GET_KONAMIID").text("konamiid"),
        Some("abc123")
    );
}

/// The server's composition: `Pes2021Config::konami` carries the posts the
/// asset service recorded, and a relaunch with another `hash` finds the player
/// created on the first launch.
#[test]
fn a_relaunch_with_another_hash_finds_the_player_created_before() {
    use pes_era_keyvalue::konami_login::{KonamiLogins, Unbound};
    let logins = KonamiLogins::new(Unbound::Admit);
    let mut net = Net::with_konami(Some(logins.clone()));

    logins.record("pe", "secret");
    net.login_pc(ConnId(21_001), "mixNs4PUt0oELL1erQoryQ==");
    let mut create = request("CMD_CREATE_PLAYER", 6);
    create.set_text("name", "peter");
    net.send(ConnId(21_001), create);
    assert_eq!(
        one(&net.take(ConnId(21_001)), "CMD_CREATE_PLAYER").text("result"),
        Some("NOERR")
    );

    // The relaunch: a new post, a new hash, a new connection.
    logins.record("pe", "secret");
    net.login_pc(ConnId(21_002), "RXjsJYAkcXk+M2oNCK2eCA==");
    net.send(ConnId(21_002), request("CMD_GET_PLAYERLIST", 7));
    let got = net.take(ConnId(21_002));
    let list = one(&got, "CMD_GET_PLAYERLIST");
    assert_eq!(list.num("player_count"), Some(1));
    assert_eq!(
        list.record("player_data").and_then(|d| d.text("name")),
        Some("peter")
    );
}
