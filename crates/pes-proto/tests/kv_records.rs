//! The single nested record grammar, checked against a captured session.
//!
//! `KvValue::List` handles `name=[{k=v},{k=v}]`, a list of records. A separate
//! capture showed a fourth value shape: a lone braced record with no
//! surrounding brackets, `name={k=v,k=v}`. The capture is a PES 2013 session
//! in `corpus/seam/`, in the `CMD_SET_GAMEENV` exchange.

use pes_proto::kv::{KvMessage, KvValue};

/// One request, verbatim from the captured PES 2013 session in `corpus/seam/`.
const SET_GAMEENV: &str = concat!(
    r#"msg="CMD_SET_GAMEENV",rqid=11,svrtype="MENU","#,
    r#"game_env={cpuLevel="NORMAL",gametime="10MINUTES",injury="NO",condition="NORMAL","#,
    r#"ball_type=0,exGame="NO",pkOnOff="NO",substitution=3,limitTime="NOSET"}"#,
);

#[test]
fn a_real_gameenv_request_parses_into_a_record() {
    let msg = KvMessage::parse_payload(SET_GAMEENV);
    assert_eq!(msg.command(), Some("CMD_SET_GAMEENV"));
    assert_eq!(msg.num("rqid"), Some(11));
    assert_eq!(msg.text("svrtype"), Some("MENU"));

    let env = msg.record("game_env").expect("game_env is a nested record");
    assert_eq!(env.len(), 9);
    assert_eq!(env.text("cpuLevel"), Some("NORMAL"));
    assert_eq!(env.text("gametime"), Some("10MINUTES"));
    assert_eq!(env.text("injury"), Some("NO"));
    assert_eq!(env.text("condition"), Some("NORMAL"));
    assert_eq!(env.num("ball_type"), Some(0));
    assert_eq!(env.text("exGame"), Some("NO"));
    assert_eq!(env.text("pkOnOff"), Some("NO"));
    assert_eq!(env.num("substitution"), Some(3));
    assert_eq!(env.text("limitTime"), Some("NOSET"));
}

/// The whole point of a grammar: what we write is what they write.
///
/// `KvMessage` stores fields in a `BTreeMap`, so `to_payload()` renders keys
/// in sorted order rather than the recorded session's insertion order - the
/// same reason `kv_lists.rs`'s equivalent test checks structure rather than
/// literal string identity. What must survive is the round trip: parsing our
/// own rendering of the recorded session message must reproduce the same message.
#[test]
fn our_encoder_reproduces_the_reference_bytes() {
    let parsed = KvMessage::parse_payload(SET_GAMEENV);
    let ours = parsed.to_payload();
    let back = KvMessage::parse_payload(&ours);
    assert_eq!(back, parsed, "a round trip must not lose anything");

    // And the shape is a lone braced record, not a bracketed list.
    assert!(ours.contains("game_env={"), "a nested record: {ours}");
    assert!(!ours.contains("game_env=[{"), "not a list of one: {ours}");
}

/// A record is neither a string, a number, nor a list, and asking for it as
/// one of those says so rather than producing something plausible.
#[test]
fn a_record_is_not_mistaken_for_another_shape() {
    let msg = KvMessage::parse_payload(SET_GAMEENV);
    assert_eq!(msg.text("game_env"), None);
    assert_eq!(msg.num("game_env"), None);
    assert_eq!(msg.list("game_env"), None);
    assert!(matches!(msg.get("game_env"), Some(KvValue::Record(_))));
}

/// The bracket scanner and the brace scanner have to agree on which one
/// fires: a value starting with '[' is still a list, even now that '{' alone
/// is also a valid value start.
#[test]
fn a_bracketed_list_of_records_still_parses_as_a_list_not_a_record() {
    let payload = r#"svrlist=[{svrtype="GATE",svrport=28017},{svrtype="FDLOBBY",svrport=28011}]"#;
    let msg = KvMessage::parse_payload(payload);
    let list = msg.list("svrlist").expect("still a list");
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].text("svrtype"), Some("GATE"));
    assert_eq!(msg.record("svrlist"), None, "not a record");
}

/// A record nested inside a list record, so both shapes have to compose.
#[test]
fn a_record_nested_inside_a_list_record_round_trips() {
    let mut inner = KvMessage::new();
    inner.set_text("cpuLevel", "NORMAL").set_num("ball_type", 0);

    let mut list_entry = KvMessage::new();
    list_entry
        .set_text("name", "Room 1")
        .set_record("game_env", inner.clone());

    let mut msg = KvMessage::new();
    msg.set_list("rooms", vec![list_entry]);

    let payload = msg.to_payload();
    let back = KvMessage::parse_payload(&payload);
    assert_eq!(
        back, msg,
        "a round trip through text must not lose anything"
    );

    let rooms = back.list("rooms").expect("rooms is a list");
    assert_eq!(rooms.len(), 1);
    let env = rooms[0].record("game_env").expect("game_env is a record");
    assert_eq!(env, &inner);
}

/// Commas and braces inside a quoted value are data, so the record scanner
/// has to be quote-aware just like the list scanner is.
#[test]
fn punctuation_inside_a_quoted_value_does_not_confuse_the_scanner() {
    let payload = r#"env={note="a,b={c}",count=2},after=1"#;
    let msg = KvMessage::parse_payload(payload);
    let env = msg.record("env").expect("parses despite the punctuation");
    assert_eq!(env.text("note"), Some("a,b={c}"));
    assert_eq!(env.num("count"), Some(2));
    assert_eq!(
        msg.num("after"),
        Some(1),
        "and the field after the record survived"
    );
}

/// An unclosed brace is malformed input, not a crash. The scanner runs to the
/// end of the text and hands whatever it collected to the inner parser.
#[test]
fn an_unclosed_brace_does_not_panic() {
    let payload = r#"env={cpuLevel="NORMAL",ball_type=0"#;
    let msg = KvMessage::parse_payload(payload);
    assert!(
        msg.record("env").is_some(),
        "still parses as a record, just an incomplete one"
    );
}

#[test]
fn an_empty_record_round_trips() {
    let mut msg = KvMessage::new();
    msg.set_record("game_env", KvMessage::new());
    assert_eq!(msg.to_payload(), "game_env={}");
    let back = KvMessage::parse_payload("game_env={}");
    assert_eq!(back.record("game_env"), Some(&KvMessage::new()));
}
