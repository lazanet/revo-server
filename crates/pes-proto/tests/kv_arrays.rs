//! The scalar array grammar, checked against a captured session.
//!
//! `KvValue::List` handles `name=[{k=v},{k=v}]`, a list of records, and
//! `KvValue::Record` handles a lone braced record. A separate capture showed
//! a fourth value shape: an array of bare scalars, no braces at all -
//! `name=["a","b"]` or `name=[1,-1]`. The capture is a PES 2013 session
//! recorded from a recorded session, in `corpus/seam/`.

use pes_proto::kv::{KvMessage, KvValue};

#[test]
fn a_real_desired_position_array_of_strings_parses() {
    let payload = r#"desiredPosition=["NO","NO","NO","NO","NO","NO","NO","NO"]"#;
    let msg = KvMessage::parse_payload(payload);
    let arr = msg
        .array("desiredPosition")
        .expect("desiredPosition is an array");
    assert_eq!(arr.len(), 8);
    for v in arr {
        assert_eq!(v.as_str(), Some("NO"));
    }
    assert_eq!(msg.to_payload(), payload);
}

#[test]
fn a_real_pid_array_of_negative_numbers_parses() {
    let payload = "pid=[3,-1,-1,-1]";
    let msg = KvMessage::parse_payload(payload);
    let arr = msg.array("pid").expect("pid is an array");
    assert_eq!(arr.len(), 4);
    assert_eq!(arr[0].as_i64(), Some(3));
    assert_eq!(arr[1].as_i64(), Some(-1));
    assert_eq!(arr[2].as_i64(), Some(-1));
    assert_eq!(arr[3].as_i64(), Some(-1));
    assert_eq!(msg.to_payload(), payload);
}

#[test]
fn a_real_video_array_of_strings_parses() {
    let payload = r#"video=["FRAME_60","FRAME_60","FRAME_60","FRAME_60"]"#;
    let msg = KvMessage::parse_payload(payload);
    let arr = msg.array("video").expect("video is an array");
    assert_eq!(arr.len(), 4);
    for v in arr {
        assert_eq!(v.as_str(), Some("FRAME_60"));
    }
    assert_eq!(msg.to_payload(), payload);
}

/// `player_data=[]` is a real payload shape, an empty list of records. The
/// bracket alone cannot tell a list from an array, so an empty bracket has to
/// keep parsing as the shape it already had rather than switching to a new,
/// equally empty one.
#[test]
fn an_empty_bracket_still_parses_as_an_empty_list_not_an_array() {
    let msg = KvMessage::parse_payload("player_data=[]");
    assert_eq!(msg.list("player_data"), Some(&[][..]));
    assert_eq!(msg.array("player_data"), None);
}

/// The discrimination is on the first character after '[', not on whether an
/// array grammar happens to exist: a bracket immediately followed by '{' is
/// still a list of records.
#[test]
fn a_bracketed_list_of_records_still_parses_as_a_list_not_an_array() {
    let msg = KvMessage::parse_payload(r#"svrlist=[{a=1},{a=2}]"#);
    let list = msg.list("svrlist").expect("still a list");
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].num("a"), Some(1));
    assert_eq!(list[1].num("a"), Some(2));
    assert_eq!(msg.array("svrlist"), None, "not an array");
}

/// A scalar array nested inside a list record, the real shape the corpus
/// uses in `room_player_list`'s `desiredPosition` field, so both shapes have
/// to compose.
#[test]
fn an_array_nested_inside_a_list_record_round_trips() {
    let payload = concat!(
        r#"list=[{ex_ip="203.0.113.5",pid=3,"#,
        r#"desiredPosition=["NO","NO","NO","NO","NO","NO","NO","NO"]}]"#,
    );
    let msg = KvMessage::parse_payload(payload);
    let list = msg.list("list").expect("list is a list");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].text("ex_ip"), Some("203.0.113.5"));
    assert_eq!(list[0].num("pid"), Some(3));
    let arr = list[0]
        .array("desiredPosition")
        .expect("desiredPosition is an array");
    assert_eq!(arr.len(), 8);
    assert_eq!(arr[0].as_str(), Some("NO"));

    let back = KvMessage::parse_payload(&msg.to_payload());
    assert_eq!(
        back, msg,
        "a round trip through text must not lose anything"
    );
}

/// Commas and brackets inside a quoted element are data, so the array
/// scanner has to be quote-aware just like the list and record scanners are.
#[test]
fn punctuation_inside_a_quoted_element_does_not_confuse_the_scanner() {
    let payload = r#"names=["a,b","[c]"],after=1"#;
    let msg = KvMessage::parse_payload(payload);
    let arr = msg.array("names").expect("parses despite the punctuation");
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0].as_str(), Some("a,b"));
    assert_eq!(arr[1].as_str(), Some("[c]"));
    assert_eq!(
        msg.num("after"),
        Some(1),
        "and the field after the array survived"
    );
}

/// An unclosed bracket is malformed input, not a crash. The scanner runs to
/// the end of the text and hands whatever it collected to the element parser.
#[test]
fn an_unclosed_bracket_does_not_panic() {
    let payload = r#"video=["FRAME_60","FRAME_60""#;
    let msg = KvMessage::parse_payload(payload);
    let arr = msg
        .array("video")
        .expect("still parses as an array, just an incomplete one");
    assert_eq!(arr.len(), 2);
}

#[test]
fn an_empty_array_round_trips() {
    let mut msg = KvMessage::new();
    msg.set_array("pid", Vec::new());
    assert_eq!(msg.to_payload(), "pid=[]");
    // An empty bracket always parses back as an empty List: see
    // `an_empty_bracket_still_parses_as_an_empty_list_not_an_array`. That is
    // a real ambiguity in the grammar, not a bug in this test.
    assert_eq!(
        KvMessage::parse_payload("pid=[]").list("pid"),
        Some(&[][..])
    );
}

#[test]
fn set_text_array_and_set_num_array_build_the_expected_payload() {
    let mut msg = KvMessage::new();
    msg.set_text_array("video", &["FRAME_60", "FRAME_60"]);
    assert_eq!(msg.to_payload(), r#"video=["FRAME_60","FRAME_60"]"#);

    let mut msg = KvMessage::new();
    msg.set_num_array("pid", &[3, -1, -1, -1]);
    assert_eq!(msg.to_payload(), "pid=[3,-1,-1,-1]");
}

/// An array is neither a string, a number, a list nor a record, and asking
/// for it as one of those says so rather than producing something plausible.
#[test]
fn an_array_is_not_mistaken_for_another_shape() {
    let msg = KvMessage::parse_payload("pid=[3,-1]");
    assert_eq!(msg.text("pid"), None);
    assert_eq!(msg.num("pid"), None);
    assert_eq!(msg.list("pid"), None);
    assert_eq!(msg.record("pid"), None);
    assert!(matches!(msg.get("pid"), Some(KvValue::Array(_))));
}

/// A nested value inside an array is dropped, and the separators follow what was
/// actually written. Skipping mid-loop would leave the preceding comma behind and
/// emit `[1,,2]`, which no parser reads.
///
/// Nothing constructs such an array from observed data. The test exists because
/// the renderer has no error path, so a malformed payload would leave the server
/// silently sending bytes a client cannot parse.
#[test]
fn a_nested_value_inside_an_array_leaves_no_stray_separator() {
    let mut m = KvMessage::new();
    m.set_array(
        "mixed",
        vec![
            KvValue::Number(1),
            KvValue::Record(KvMessage::new()),
            KvValue::Number(2),
        ],
    );
    assert_eq!(m.to_payload(), "mixed=[1,2]");

    let mut only_nested = KvMessage::new();
    only_nested.set_array("empty", vec![KvValue::List(Vec::new())]);
    assert_eq!(only_nested.to_payload(), "empty=[]");
}
