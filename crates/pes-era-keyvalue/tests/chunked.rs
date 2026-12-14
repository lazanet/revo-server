//! A message too large for one frame, arriving in pieces.
//!
//! `CMD_SET_AVATAR` carries 12,288 bytes as hex text and the message that
//! results is 24,727 bytes, which a retail PES 2013 sends as twenty-five frames
//! on packet ids 0x0070, 0x0071 and 0x0072 rather than the key-value envelope's
//! 0x0060. A server that does not know them answers nothing - there is no
//! command name to refuse - and the client waits for an acknowledgement that
//! never comes and reports the timeout as "Unable to connect."
//!
//! These build the frames the way the client does and check the service puts
//! them back together, answers once, and answers on the ordinary envelope.

use pes_era_keyvalue::envelope::{
    self, Chunk, CHUNK_FIRST_ID, CHUNK_LAST_ID, CHUNK_MORE_ID, ENVELOPE_ID,
};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::{PacketBuf, TitleProfile};

fn service() -> LobbyProfile {
    LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default())
}

/// One frame body, built the way the client builds it: the chunk's own header,
/// its slice, then Blowfish over the whole thing.
fn chunk_body(kind: Chunk, total: u32, slice: &[u8]) -> Vec<u8> {
    let mut plain = Vec::new();
    if kind == Chunk::First {
        plain.extend_from_slice(&total.to_be_bytes());
        plain.extend_from_slice(&(slice.len() as u32).to_be_bytes());
        plain.extend_from_slice(&total.to_be_bytes());
        plain.push(0);
    } else {
        plain.extend_from_slice(&(slice.len() as u32).to_be_bytes());
    }
    plain.extend_from_slice(slice);
    // Blowfish takes eight-byte blocks; the client pads and the declared slice
    // length is what says where the real bytes stop.
    while plain.len() % 8 != 0 {
        plain.push(0);
    }
    let cipher = LoginCipher::pes2013().expect("cipher");
    cipher.encrypt(&mut plain).expect("encrypt");
    plain
}

fn packet(id: u16, body: Vec<u8>) -> Packet {
    Packet::new(id, 0, body)
}

/// The payload a real client sent, in miniature: the same command, the same
/// field names, a shorter avatar.
fn avatar_message(hex_bytes: usize) -> String {
    let data = "AB".repeat(hex_bytes);
    format!(
        "rqid=9,svrtype=\"MENU\",pid=1,avatar_data_size={},avatar_data=\"{}\",\
         avatar_md5=\"45b5690ef07c5a1adcc382dbc59ee0b0\",client=\"NETCLIENT\",\
         msg=\"CMD_SET_AVATAR\"",
        hex_bytes, data,
    )
}

/// Split a payload the way the client does and feed it in, returning whatever
/// the service wrote out.
fn feed(service: &LobbyProfile, payload: &str, chunk: usize) -> Vec<KvMessage> {
    let bytes = payload.as_bytes();
    let total = bytes.len() as u32;
    let pieces: Vec<&[u8]> = bytes.chunks(chunk).collect();
    let mut out = PacketBuf::new();
    for (i, piece) in pieces.iter().enumerate() {
        let (kind, id) = if i == 0 {
            (Chunk::First, CHUNK_FIRST_ID)
        } else if i == pieces.len() - 1 {
            (Chunk::Last, CHUNK_LAST_ID)
        } else {
            (Chunk::More, CHUNK_MORE_ID)
        };
        let answered =
            service.handle_directly(&packet(id, chunk_body(kind, total, piece)), &mut out);
        assert!(
            answered,
            "every chunk is the service's to absorb, piece {i}"
        );
    }
    let cipher = LoginCipher::pes2013().expect("cipher");
    out.iter()
        .map(|(id, body)| {
            assert_eq!(
                id, ENVELOPE_ID,
                "a reply travels on the envelope, not a chunk id"
            );
            envelope::decode_body(&cipher, body).expect("a reply we sent must decode")
        })
        .collect()
}

#[test]
fn a_message_split_across_frames_is_answered_once_it_is_whole() {
    let payload = avatar_message(64);
    let replies = feed(&service(), &payload, 100);
    assert_eq!(replies.len(), 1, "one message, one reply");
    assert_eq!(replies[0].text(envelope::MSG), Some("CMD_SET_AVATAR"));
    assert_eq!(replies[0].text(envelope::RESULT), Some("NOERR"));
    assert_eq!(
        replies[0].num(envelope::RQID),
        Some(9),
        "the reply echoes the rqid"
    );
}

/// The shape a real client actually sends: one first frame, many middles, one
/// last. Twenty-five frames is what the capture holds.
#[test]
fn twenty_odd_frames_produce_exactly_one_reply() {
    let payload = avatar_message(4096);
    assert!(payload.len() > 8000, "big enough to need many frames");
    let replies = feed(&service(), &payload, 1011);
    assert_eq!(replies.len(), 1, "not one reply per frame");
    assert_eq!(replies[0].text(envelope::MSG), Some("CMD_SET_AVATAR"));
}

/// The header the first frame carries is longer than the others', and reading
/// the wrong field as the slice length is the mistake that produces a
/// 24,727-byte read out of a 1024-byte frame.
#[test]
fn the_first_frames_header_declares_the_total_and_then_its_own_slice() {
    let slice = b"hello";
    let cipher = LoginCipher::pes2013().expect("cipher");
    let mut plain = chunk_body(Chunk::First, 1234, slice);
    cipher.decrypt(&mut plain).expect("decrypt");
    let (got, total) = envelope::chunk_slice(Chunk::First, &plain).expect("parses");
    assert_eq!(
        got, slice,
        "the slice is this frame's, not the whole transfer"
    );
    assert_eq!(total, Some(1234), "and the total is carried beside it");

    let mut plain = chunk_body(Chunk::More, 1234, slice);
    cipher.decrypt(&mut plain).expect("decrypt");
    let (got, total) = envelope::chunk_slice(Chunk::More, &plain).expect("parses");
    assert_eq!(got, slice);
    assert_eq!(total, None, "a continuation does not restate the total");
}

/// A truncated frame must not be read past its end.
#[test]
fn a_chunk_that_does_not_fit_its_frame_is_refused_rather_than_read_past() {
    let mut plain = Vec::new();
    plain.extend_from_slice(&9999u32.to_be_bytes());
    plain.extend_from_slice(b"short");
    assert!(envelope::chunk_slice(Chunk::More, &plain).is_none());
}

/// A continuation with nothing open is a dropped frame, not a reply.
#[test]
fn a_continuation_with_no_transfer_open_answers_nothing() {
    let service = service();
    let mut out = PacketBuf::new();
    let absorbed = service.handle_directly(
        &packet(CHUNK_MORE_ID, chunk_body(Chunk::More, 10, b"orphan")),
        &mut out,
    );
    assert!(absorbed, "it is still this service's frame");
    assert_eq!(out.iter().count(), 0, "and there is nothing to answer");
}

/// A second transfer replaces an abandoned one rather than appending to it.
#[test]
fn a_new_transfer_discards_whatever_was_in_flight() {
    let service = service();
    let mut out = PacketBuf::new();
    // Start one and abandon it.
    service.handle_directly(
        &packet(CHUNK_FIRST_ID, chunk_body(Chunk::First, 9999, b"abandoned")),
        &mut out,
    );
    // Then send a whole one.
    let replies = feed(&service, &avatar_message(8), 60);
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].text(envelope::MSG), Some("CMD_SET_AVATAR"));
}

/// The ids are the client's and are checked by name, because a typo here is a
/// command that silently never arrives.
#[test]
fn the_three_ids_are_the_ones_the_client_sends() {
    assert_eq!(CHUNK_FIRST_ID, 0x0070);
    assert_eq!(CHUNK_MORE_ID, 0x0071);
    assert_eq!(CHUNK_LAST_ID, 0x0072);
    assert_eq!(ENVELOPE_ID, 0x0060, "and none of them is the envelope");
    for (id, kind) in [
        (0x0070, Chunk::First),
        (0x0071, Chunk::More),
        (0x0072, Chunk::Last),
    ] {
        assert_eq!(Chunk::of(id), Some(kind));
    }
    assert_eq!(Chunk::of(ENVELOPE_ID), None);
    let _ = Context::Menu;
}

/// What this server splits, it must be able to put back together.
///
/// The decoder was written from a capture and the encoder from the decoder's
/// description. A round trip is what keeps the two halves of a framing from
/// drifting: an encoder that is wrong in the same way as its own reader passes
/// every test written against either one alone.
#[test]
fn a_split_payload_reassembles_to_itself() {
    use pes_era_keyvalue::envelope::{self, Chunk};

    // Long enough to need three frames, and not a multiple of anything.
    let payload: String = (0..3000)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect::<String>();
    let frames = envelope::chunk_payload(&payload, 0).expect("this is over one frame");
    assert!(
        frames.len() >= 3,
        "expected several frames, got {}",
        frames.len()
    );

    let ids: Vec<u16> = frames.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids[0], envelope::CHUNK_FIRST_ID);
    assert_eq!(*ids.last().unwrap(), envelope::CHUNK_LAST_ID);
    for id in &ids[1..ids.len() - 1] {
        assert_eq!(*id, envelope::CHUNK_MORE_ID);
    }

    let mut rebuilt = Vec::new();
    let mut declared = None;
    for (id, body) in &frames {
        // Every frame's body is a whole number of cipher blocks.
        assert_eq!(body.len() % 8, 0, "frame body is not block-aligned");
        assert!(
            body.len() <= envelope::MAX_FRAME_BODY,
            "frame body is over the limit"
        );
        let kind = Chunk::of(*id).expect("a chunk id");
        let (slice, total) = envelope::chunk_slice(kind, body).expect("the header fits");
        if let Some(total) = total {
            declared = Some(total);
        }
        rebuilt.extend_from_slice(slice);
    }
    assert_eq!(
        declared,
        Some(payload.len() as u32),
        "the first frame declares the total"
    );
    assert_eq!(String::from_utf8(rebuilt).unwrap(), payload);

    // And what fits in one frame is not split at all.
    assert!(envelope::chunk_payload("short", 0).is_none());
}

/// A split always ends with a LAST frame, however little is being split.
///
/// The round trip above uses a payload long enough for three frames, so it
/// never exercised a message that is over the threshold but still fits in one
/// chunk. That case emitted a single CHUNK_FIRST_ID frame with no
/// CHUNK_LAST_ID, and a client given one waits for the rest of a message that
/// is never coming - observed, hanging on the gate's first reply.
#[test]
fn even_the_smallest_split_ends_with_a_last_frame() {
    use pes_era_keyvalue::envelope::{self, Chunk};

    // Just over the default threshold, so it splits into as few frames as the
    // format allows.
    let payload = "k=v,".repeat(envelope::MAX_FRAME_BODY / 4 + 8);
    let frames = envelope::chunk_payload(&payload, 0).expect("over one frame");
    assert!(frames.len() >= 2, "a split must have at least two frames");
    assert_eq!(frames[0].0, envelope::CHUNK_FIRST_ID);
    assert_eq!(frames.last().unwrap().0, envelope::CHUNK_LAST_ID);

    let mut rebuilt = Vec::new();
    for (id, body) in &frames {
        let kind = Chunk::of(*id).expect("a chunk id");
        let (slice, _) = envelope::chunk_slice(kind, body).expect("the header fits");
        rebuilt.extend_from_slice(slice);
    }
    assert_eq!(String::from_utf8(rebuilt).unwrap(), payload);
}

/// A split message the World answers goes to the World, parked under its own
/// request number, like an unsplit one. PES 2013 splits its cup team
/// (`CMD_SET_COMPLG_TEAM`, observed at 7 KB); answered in place it never
/// reached the World and the client waited for a reply that never came.
#[test]
fn a_split_message_the_world_answers_is_routed_and_parked() {
    let service = service();
    let members = "{gameplayer_id=1,uniform_number=1},".repeat(200);
    let payload = format!(
        "rqid=31,svrtype=\"MENU\",client=\"NETCLIENT\",team_id=101,team_name=\"T\",member_num=200,member=[{members}],msg=\"CMD_SET_COMPLG_TEAM\""
    );
    let bytes = payload.as_bytes();
    let pieces: Vec<&[u8]> = bytes.chunks(1000).collect();
    let mut out = PacketBuf::new();
    for (i, piece) in pieces.iter().enumerate() {
        let last = i == pieces.len() - 1;
        let (kind, id) = if i == 0 {
            (Chunk::First, CHUNK_FIRST_ID)
        } else if last {
            (Chunk::Last, CHUNK_LAST_ID)
        } else {
            (Chunk::More, CHUNK_MORE_ID)
        };
        let frame = packet(id, chunk_body(kind, bytes.len() as u32, piece));
        if !last {
            assert!(service.handle_directly(&frame, &mut out));
            continue;
        }
        let park = service
            .park(&frame)
            .expect("the last piece is parked as the whole request");
        assert_eq!(
            (park.command.as_str(), park.correlation),
            ("CMD_SET_COMPLG_TEAM", 31)
        );
        assert!(
            !service.handle_directly(&frame, &mut out),
            "left for the World"
        );
        match service.parse(pes_world::ConnId(5), &frame) {
            pes_runtime::Parsed::Command(pes_world::Command::SetCompetitionTeam {
                team, ..
            }) => assert_eq!(team.id, 101),
            other => panic!("expected the World's command, got {other:?}"),
        }
    }
    assert!(out.iter().next().is_none(), "nothing answered in place");
}

/// A split save answered in place still reaches the World whole. PES 2013
/// splits `CMD_SET_GAMEPLAN` (observed, 2,633 bytes); its save was read from
/// the last piece alone, nothing was kept, and the `CMD_GET_GAMEPLAN` that
/// follows it answered ERR_DATANOTFOUND, which ended Master League Online.
#[test]
fn a_split_save_answered_in_place_keeps_its_whole_side_effect() {
    use pes_era_keyvalue::player_settings::PlayerSettings;
    use pes_era_keyvalue::service::ContextHandler;
    use pes_world::command::Message;
    use pes_world::ids::ProfileId;
    use pes_world::model::Name;

    let conn = pes_world::ConnId(0x2013_0000_0042);
    let service = LobbyProfile::menu_and_rooms_with_profiles(
        Title::Pes2013,
        MenuHandler::default().with_player_settings(PlayerSettings::default()),
        None,
    );
    let mut select = KvMessage::new();
    select
        .set_text("msg", "CMD_SET_CURRENTPLAYER")
        .set_num("rqid", 1)
        .set_num("pid", 2);
    service.handler().world_command(conn, &select);
    service.handler().render_world_for(
        conn,
        &Message::ProfileSelected {
            profile: ProfileId(2),
            name: Name::new("p"),
            detail: None,
        },
    );

    let plan = "0A".repeat(1256);
    let payload = format!(
        "rqid=88,svrtype=\"MENU\",client=\"NETCLIENT\",gameplan_data_size=1256,gameplan_data=\"{plan}\",mode=\"ML\",msg=\"CMD_SET_GAMEPLAN\""
    );
    let bytes = payload.as_bytes();
    let pieces: Vec<&[u8]> = bytes.chunks(1000).collect();
    let mut out = PacketBuf::new();
    let mut effect = None;
    for (i, piece) in pieces.iter().enumerate() {
        let last = i == pieces.len() - 1;
        let (kind, id) = if i == 0 {
            (Chunk::First, CHUNK_FIRST_ID)
        } else if last {
            (Chunk::Last, CHUNK_LAST_ID)
        } else {
            (Chunk::More, CHUNK_MORE_ID)
        };
        let frame = packet(id, chunk_body(kind, bytes.len() as u32, piece));
        assert!(
            service.handle_directly(&frame, &mut out),
            "answered in place"
        );
        if last {
            effect = service.side_effect(conn, &frame);
        }
    }
    match effect {
        Some(pes_world::Command::SaveProfileData { key, fields, .. }) => {
            assert_eq!(key, "pes2013.gameplan.ML");
            assert!(fields
                .iter()
                .any(|(k, v)| k == "gameplan_data" && v == &plan));
        }
        other => panic!("expected the plan's save, got {other:?}"),
    }
}
