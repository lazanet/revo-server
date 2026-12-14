//! Every PES 2013 reply must parse under the client's own record grammar.
//!
//! The grammar is read from the client, not from any server. A dump of the
//! running PES 2013 tokenizes a key-value payload in `FUN_00ce49b0` - quoted
//! strings whole, and `= { } [ ] ,` as single-character tokens - and builds
//! the record in `FUN_00ce4610`:
//!
//! ```text
//! record := field (',' field)*
//! field  := key '=' value           a key not followed by '=' fails the parse
//! value  := scalar | '{' record '}' | '[' (value (',' value)*)? ']'
//! ```
//!
//! A reply that fails this is not partly read. It is dropped whole, `rqid`
//! with it, so the request it answers is never matched and times out as
//! `ERR_CLIENT_TIMEOUT` - "Unable to connect." on screen. That is what one
//! `teamLog[0]=0` in the `CMD_GET_PLAYERINFO` reply did to a retail client:
//! the reply arrived, reassembled and complete, and was thrown away.
//!
//! The bracketed names in the client's image (`teamLog[`, `bklist[`, `ilist[`)
//! are the paths its getters build to index INTO a list. They are never keys.

use pes_era_keyvalue::account::{AccountProfile, ACCOUNT_COMMANDS};
use pes_era_keyvalue::envelope;
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler, MENU_COMMANDS};
use pes_era_keyvalue::room::ROOM_COMMANDS;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::kv::KvMessage;
use pes_proto::Title;

/// The tokenizer, as `FUN_00ce49b0` splits a payload.
fn tokens(payload: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut chars = payload.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                // A quoted string is one token, quotes included, up to the next
                // unescaped quote.
                let mut s = String::from('"');
                while let Some(d) = chars.next() {
                    s.push(d);
                    if d == '\\' {
                        if let Some(e) = chars.next() {
                            s.push(e);
                        }
                    } else if d == '"' {
                        break;
                    }
                }
                out.push(s);
            }
            '=' | '{' | '}' | '[' | ']' | ',' => {
                if !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                out.push(c.to_string());
            }
            ' ' | '\t' => {
                if !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
            }
            _ => word.push(c),
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

fn is_delim(t: &str) -> bool {
    matches!(t, "=" | "{" | "}" | "[" | "]" | ",")
}

/// `FUN_00ce4610`: a record, ending at `}` or at the end of input.
fn record(t: &[String], mut i: usize) -> Result<usize, String> {
    loop {
        let key = t.get(i).ok_or("expected a key")?;
        if is_delim(key) {
            return Err(format!("expected a key at token {i}, found `{key}`"));
        }
        if t.get(i + 1).map(String::as_str) != Some("=") {
            return Err(format!(
                "key `{key}` is followed by `{}`, not `=`",
                t.get(i + 1).map(String::as_str).unwrap_or("end")
            ));
        }
        i = value(t, i + 2)?;
        match t.get(i).map(String::as_str) {
            Some(",") => i += 1,
            Some("}") | None => return Ok(i),
            Some(other) => return Err(format!("expected `,` or `}}`, found `{other}`")),
        }
    }
}

fn value(t: &[String], i: usize) -> Result<usize, String> {
    match t.get(i).map(String::as_str) {
        Some("{") => {
            let j = record(t, i + 1)?;
            if t.get(j).map(String::as_str) != Some("}") {
                return Err("a record is not closed".into());
            }
            Ok(j + 1)
        }
        Some("[") => {
            let mut j = i + 1;
            if t.get(j).map(String::as_str) == Some("]") {
                return Ok(j + 1);
            }
            loop {
                j = value(t, j)?;
                match t.get(j).map(String::as_str) {
                    Some(",") => j += 1,
                    Some("]") => return Ok(j + 1),
                    other => return Err(format!("expected `,` or `]` in a list, found {other:?}")),
                }
            }
        }
        Some(s) if !is_delim(s) => Ok(i + 1),
        other => Err(format!("expected a value, found {other:?}")),
    }
}

fn parses(payload: &str) -> Result<(), String> {
    let t = tokens(payload);
    let end = record(&t, 0)?;
    if end != t.len() {
        return Err(format!(
            "trailing tokens from {end}: `{}`",
            t[end..].join("")
        ));
    }
    Ok(())
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_num(envelope::RQID, 1);
    m
}

#[test]
fn the_grammar_rejects_what_the_client_rejects() {
    assert!(parses(r#"msg="X",rqid=1,teamLog=[0,0,0],svrlist=[{a=1,b="x"},{a=2}],e=[]"#).is_ok());
    assert!(parses(r#"msg="X",teamLog[0]=0"#).is_err(), "an indexed key");
    assert!(
        parses(r#"msg="X",bklist[0].name="a""#).is_err(),
        "an indexed record key"
    );
}

#[test]
fn every_2013_reply_parses_as_the_client_parses_it() {
    let mut failures = Vec::new();
    let mut checked = 0usize;
    let lobby = LobbyProfile::stateless(Title::Pes2013, MenuHandler::default());
    let account = AccountProfile::new(Title::Pes2013);
    let commands: Vec<&str> = MENU_COMMANDS
        .iter()
        .chain(ROOM_COMMANDS)
        .chain(ACCOUNT_COMMANDS)
        .copied()
        .collect();
    let handlers: [&dyn ContextHandler; 2] = [lobby.handler(), account.handler()];
    for handler in handlers {
        for command in &commands {
            let request = request(command);
            let Some(reply) = handler.answer(&request) else {
                continue;
            };
            for frame in std::iter::once(reply.clone()).chain(handler.follow_up(&request, &reply)) {
                checked += 1;
                let payload = frame.to_payload();
                if let Err(why) = parses(&payload) {
                    failures.push(format!("{command}: {why}\n    {payload}"));
                }
            }
        }
    }

    // Writers whose lists are empty in a stateless handler, asked directly with
    // an entry in hand so the list has something to spell.
    let mut info = KvMessage::new();
    pes_era_keyvalue::gateinfo::GateInfo::default()
        .with_information(vec![pes_era_keyvalue::gateinfo::InformationItem::new(
            1, 1788302759, "Test", "Hello",
        )])
        .write_information(&mut info);
    let mut player = KvMessage::new();
    pes_era_keyvalue::playerinfo::PlayerInfo::default().write_into(&mut player);
    let phantom = pes_era_keyvalue::bridge::Phantom::parse("900@10.0.0.1:5740");
    let me = pes_world::model::Profile::new(
        pes_world::ids::ProfileId(1),
        pes_world::ids::UserId(1),
        pes_world::model::Name::new("tester"),
    );
    let lobby_list = pes_era_keyvalue::pes2013_lists::block_player_list(&[me], phantom.as_ref());
    let room = pes_world::model::RoomDetail {
        id: pes_world::ids::RoomId(1),
        name: "Room".into(),
        locked: false,
        occupants: Vec::new(),
        match_state: Default::default(),
        match_minutes: 10,
        client_options: Vec::new(),
    };
    let room_list = pes_era_keyvalue::pes2013_lists::room_list(&[room], phantom.as_ref());
    for (what, frame) in [
        ("information list", info),
        ("player record", player),
        ("lobby player list", lobby_list),
        ("room list", room_list),
    ] {
        checked += 1;
        if let Err(why) = parses(&frame.to_payload()) {
            failures.push(format!("{what}: {why}"));
        }
    }

    // The World's social replies, which a stateless handler never sends, each
    // with an entry so every list has something to spell.
    let entry = pes_world::model::SocialEntry {
        profile: pes_world::ids::ProfileId(2),
        name: pes_world::model::Name::new("friend"),
        blocked: false,
        online: true,
        location: None,
    };
    let mail = pes_world::model::Mail {
        id: pes_world::ids::MailId(1),
        from: pes_world::ids::ProfileId(1),
        from_name: pes_world::model::Name::new("tester"),
        to: pes_world::ids::ProfileId(2),
        to_name: pes_world::model::Name::new("friend"),
        subject: "Match?".into(),
        body: "Now, \"quoted\", with commas".into(),
        sent_at: 1788302759,
        read: false,
    };
    use pes_world::command::Message;
    use pes_world::model::{MailFolder, RejectList};
    for message in [
        Message::SocialOverview {
            friends: vec![entry.clone()],
            sent: vec![entry.clone()],
            received: vec![],
        },
        Message::FriendList(vec![entry.clone()]),
        Message::FriendRequestReceived {
            from: pes_world::ids::ProfileId(2),
        },
        Message::MatchRejectList {
            list: RejectList::Match,
            entries: vec![entry.clone()],
        },
        Message::MailSent { mail: mail.id },
        Message::MailReceived(Box::new(mail.clone())),
        Message::MailList {
            folder: MailFolder::Sent,
            mails: vec![mail.clone()],
        },
        Message::MailList {
            folder: MailFolder::Inbox,
            mails: vec![mail.clone()],
        },
        Message::MailDetail {
            folder: MailFolder::Inbox,
            mail: Box::new(mail.clone()),
        },
    ] {
        for frame in pes_era_keyvalue::pes2013_social::render(&message).expect("rendered") {
            checked += 1;
            if let Err(why) = parses(&frame.to_payload()) {
                failures.push(format!("{message:?}: {why}"));
            }
        }
    }

    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(
        checked > 50,
        "only {checked} frames were rendered; the walk is not reaching them"
    );
}
