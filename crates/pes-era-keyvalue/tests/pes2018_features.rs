//! PES 2018's typed replies for the commands that used to get the
//! acknowledgement (`src/pes2018_features.rs`): every field a reply carries is
//! one PES 2018's decoder reads, in the type it reads, and the two commands
//! that keep player data keep it.

use std::collections::BTreeSet;

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2018_features::{shaped, QUICKMATCH_KEY, SHAPES};
use pes_era_keyvalue::pes2018_reply::conform_for;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_era_keyvalue::schema;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, KvValue, Title};
use pes_world::ConnId;

const PLATFORM: i64 = 141458799;
const CONN: ConnId = ConnId(9);

fn steam_id() -> u64 {
    0x0110_0001_0000_0000 | PLATFORM as u64
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 1);
    m
}

fn logged_in(config: &Pes2021Config) -> Pes2021Profile {
    let service = profile(Title::Pes2018, config);
    config.accounts.remember_steam_id(&steam_id().to_string());
    config.accounts.create("Striker");
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{:x}", steam_id()));
    service.handler().answer(&login);
    let mut select = request("CMD_SET_CURRENTPLAYER");
    select.set_num("player_id", 1);
    service.handler().answer(&select);
    for step in [&login, &select] {
        service.handler().world_side_effect(CONN, step);
    }
    service
}

fn wire(service: &Pes2021Profile, request: KvMessage) -> KvMessage {
    let command = request.command().unwrap_or("?").to_string();
    let reply = service
        .handler()
        .answer(&request)
        .unwrap_or_else(|| panic!("{command} answered"));
    conform_for(Title::Pes2018, &reply)
}

fn names(m: &KvMessage, out: &mut BTreeSet<String>) {
    for (k, v) in m.iter() {
        out.insert(k.to_string());
        match v {
            KvValue::Record(r) => names(r, out),
            KvValue::List(l) => l.iter().for_each(|r| names(r, out)),
            _ => {}
        }
    }
}

fn reads_of(command: &str) -> BTreeSet<String> {
    schema::for_title(Title::Pes2018)
        .and_then(|s| s.get(command))
        .unwrap_or_else(|| panic!("{command} is in PES 2018's schema"))
        .reads
        .iter()
        .map(|(n, _)| n.clone())
        .collect()
}

/// A typo in a spec would otherwise send a field the client never reads.
#[test]
fn every_spec_names_only_fields_the_decoder_reads() {
    for (command, spec) in SHAPES {
        let reply = shaped(spec, &request(command), KvMessage::new());
        let mut sent = BTreeSet::new();
        names(&reply, &mut sent);
        let reads = reads_of(command);
        for name in sent {
            assert!(reads.contains(&name), "{command}: {name} is not read");
        }
    }
}

/// The type guard of `conform_for` changes nothing in a spec's reply: every
/// number is sent where the decoder reads a number, and so on.
#[test]
fn every_spec_is_already_in_the_decoders_types() {
    for (command, spec) in SHAPES {
        let reply = shaped(spec, &request(command), KvMessage::new());
        assert_eq!(
            conform_for(Title::Pes2018, &reply),
            reply,
            "{command}: a field is in the wrong type"
        );
    }
}

/// Through the real chain: a command that spends funds is refused for want of
/// them, and every other one is answered with its fields and not the
/// acknowledgement alone.
#[test]
fn the_profile_answers_each_command_with_its_fields() {
    let service = logged_in(&Pes2021Config::default());
    for (command, _) in SHAPES {
        let reply = wire(&service, request(command));
        let result = reply.text("result").unwrap_or_default();
        if result.starts_with("ERR_INSUFFICIENT") {
            continue;
        }
        assert_eq!(result, "NOERR", "{command}");
        assert!(
            reply
                .iter()
                .any(|(k, _)| !["msgid", "msg", "rqid", "result"].contains(&k)),
            "{command}: the acknowledgement alone"
        );
        let mut sent = BTreeSet::new();
        names(&reply, &mut sent);
        let reads = reads_of(command);
        for name in sent {
            assert!(
                reads.contains(&name) || ["msg", "svrtype", "client"].contains(&name.as_str()),
                "{command}: {name} is not read"
            );
        }
    }
}

#[test]
fn a_request_id_is_echoed_where_the_reply_names_it() {
    let service = logged_in(&Pes2021Config::default());
    let mut ask = request("CMD_REQWATCH_BLOCK");
    ask.set_num("block_id", 4);
    let reply = wire(&service, ask);
    let block = reply.record("block").expect("a block");
    assert_eq!(block.num("block_id"), Some(4));
    assert_eq!(block.num("block_user_count"), Some(0));
}

#[test]
fn quick_match_filters_are_read_back_as_saved() {
    let config = Pes2021Config {
        settings: PlayerSettings::default(),
        ..Default::default()
    };
    let service = logged_in(&config);
    let blank = wire(&service, request("CMD_GET_QUICKMATCHOPTION"));
    assert_eq!(blank.text("is_league"), Some(""));

    let mut save = request("CMD_SET_QUICKMATCHOPTION");
    for (k, v) in [
        ("is_pass_level", "YES"),
        ("rating_level", "2"),
        ("ping_level", "1"),
        ("team_class", "ALL"),
        ("is_league", "NO"),
        ("is_team_power_lv", "YES"),
    ] {
        save.set_text(k, v);
    }
    assert_eq!(wire(&service, save.clone()).text("result"), Some("NOERR"));
    assert!(
        service.handler().world_side_effect(CONN, &save).is_some(),
        "the filters are kept"
    );

    let got = wire(&service, request("CMD_GET_QUICKMATCHOPTION"));
    assert_eq!(got.text("is_pass_level"), Some("YES"));
    assert_eq!(got.text("rating_level"), Some("2"));
    assert_eq!(got.text("team_class"), Some("ALL"));
    assert_eq!(got.text("is_team_power_lv"), Some("YES"));
    let _ = QUICKMATCH_KEY;
}

#[test]
fn gp_achievement_bits_are_merged_and_returned() {
    let service = logged_in(&Pes2021Config::default());
    let mut save = request("CMD_SET_GP_ACHIEVEMENT");
    save.set_num_array("new_achievement_bit_array", &[5, 2]);
    let reply = wire(&service, save.clone());
    assert_eq!(reply.num("all_gp"), Some(0));
    assert_eq!(
        reply.array("all_achievement_bit_array").map(<[_]>::len),
        Some(2)
    );
    assert!(service.handler().world_side_effect(CONN, &save).is_some());
}

/// The other titles' chains do not see these shapes.
#[test]
fn another_title_keeps_its_own_answers() {
    let config = Pes2021Config::default();
    let service = profile(Title::Pes2019, &config);
    let reply = service
        .handler()
        .answer(&request("CMD_GET_OFTEN_USED_TEAM_LIST"))
        .expect("answered");
    assert!(reply.get("used_team_id_list_num").is_none());
}
