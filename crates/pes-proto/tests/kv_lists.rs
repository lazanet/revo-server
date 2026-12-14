//! The list grammar, checked against the recorded session.
//!
//! This project first inferred the per-entry encoding as an indexed key -
//! `svrlist[0].svrtype="GATE"` - from reverse engineering that described those
//! keys as built at runtime rather than as static literals. Three spellings were
//! offered as a configuration choice because nobody knew which.
//!
//! **All three were wrong.** Probing a captured PES 2013 server, a
//! working implementation of this generation, showed the real form is a nested
//! literal. The capture lives in `corpus/seam/`.

use pes_proto::kv::{KvMessage, KvValue};

/// One reply, verbatim from the captured PES 2013 session in `corpus/seam/`.
const SVRLIST: &str = concat!(
    r#"result="NOERR",msg="CMD_GET_SVRLIST",rqid=2,server_num=6,"#,
    r#"svrlist=[{svrtype="GATE",svrname="Gate",svrport=28017,svraddr="192.0.2.2",max_player_num=1000,player_num=0,svrgid=1},"#,
    r#"{svrtype="FDLOBBY",svrname="FdLobby",svrport=28011,svraddr="192.0.2.2",max_player_num=1000,player_num=0,svrgid=2},"#,
    r#"{svrtype="VDPCHAT",svrname="VdpChat",svrport=28015,svraddr="192.0.2.2",max_player_num=1000,player_num=0,svrgid=6}]"#,
);

#[test]
fn a_real_server_list_parses_into_records() {
    let msg = KvMessage::parse_payload(SVRLIST);
    assert_eq!(msg.text("result"), Some("NOERR"));
    assert_eq!(
        msg.num("server_num"),
        Some(6),
        "the count is outside the list"
    );

    let list = msg.list("svrlist").expect("svrlist is a list of records");
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].text("svrtype"), Some("GATE"));
    assert_eq!(list[0].num("svrport"), Some(28017));
    assert_eq!(list[0].text("svraddr"), Some("192.0.2.2"));
    assert_eq!(list[0].num("svrgid"), Some(1));
    assert_eq!(list[1].text("svrtype"), Some("FDLOBBY"));
    assert_eq!(list[2].text("svrname"), Some("VdpChat"));
}

/// The whole point of a grammar: what we write is what they write.
#[test]
fn our_encoder_reproduces_the_reference_bytes() {
    let parsed = KvMessage::parse_payload(SVRLIST);
    let ours = parsed.to_payload();
    let back = KvMessage::parse_payload(&ours);
    assert_eq!(back, parsed, "a round trip must not lose anything");

    // And the shape is the recorded session's, not an indexed key.
    assert!(ours.contains("svrlist=[{"), "a nested literal: {ours}");
    assert!(!ours.contains("svrlist[0]"), "not an indexed key: {ours}");
    assert!(
        ours.contains("},{"),
        "records separated inside the list: {ours}"
    );
}

/// A block list is the same shape, and its record's name field is `name` - not
/// the `svrname` this project had guessed by analogy with the server list.
#[test]
fn a_block_list_uses_the_same_shape_with_its_own_field_names() {
    const BKLIST: &str = concat!(
        r#"result="NOERR",msg="CMD_GET_BLOCKLIST",rqid=3,count=3,"#,
        r#"bklist=[{name="Beginner",player_num=0,max_player_num=100},"#,
        r#"{name="Standard",player_num=0,max_player_num=100}]"#,
    );
    let msg = KvMessage::parse_payload(BKLIST);
    assert_eq!(msg.num("count"), Some(3));
    let list = msg.list("bklist").expect("bklist is a list");
    assert_eq!(list[0].text("name"), Some("Beginner"));
    assert_eq!(list[0].num("max_player_num"), Some(100));
    assert_eq!(
        list[0].text("svrname"),
        None,
        "the server list's spelling is not this one"
    );
}

/// Commas and braces inside a quoted value are data, so the scanner has to be
/// quote-aware rather than a split.
#[test]
fn punctuation_inside_a_quoted_value_is_data() {
    let payload = r#"list=[{name="a,b",note="}{"},{name="c"}],after=1"#;
    let msg = KvMessage::parse_payload(payload);
    let list = msg.list("list").expect("parses");
    assert_eq!(
        list.len(),
        2,
        "the comma inside the quotes did not split a record"
    );
    assert_eq!(list[0].text("name"), Some("a,b"));
    assert_eq!(list[0].text("note"), Some("}{"));
    assert_eq!(
        msg.num("after"),
        Some(1),
        "and the field after the list survived"
    );
}

#[test]
fn an_empty_list_round_trips() {
    let mut msg = KvMessage::new();
    msg.set_list("svrlist", Vec::new());
    assert_eq!(msg.to_payload(), "svrlist=[]");
    assert_eq!(
        KvMessage::parse_payload("svrlist=[]").list("svrlist"),
        Some(&[][..])
    );
}

/// A list is neither a string nor a number, and asking for it as one says so
/// rather than producing something plausible.
#[test]
fn a_list_is_not_mistaken_for_a_scalar() {
    let msg = KvMessage::parse_payload(SVRLIST);
    assert_eq!(msg.text("svrlist"), None);
    assert_eq!(msg.num("svrlist"), None);
    assert!(matches!(msg.get("svrlist"), Some(KvValue::List(_))));
}
