//! The runtime serves both eras, or it does not.
//!
//! The rest of the test suite drives a fixed-binary title, because that is the
//! one with a finished profile. That leaves a gap this file fills: nothing else
//! would notice if the runtime quietly assumed numeric packet ids, and the whole
//! point of the era split is that it must not.
//!
//! So this defines a stub key-value profile - commands named by a string inside
//! one envelope, exactly as PES 2010 onwards works - and checks it can do the
//! things a real one will need: dispatch by name, be recorded by name when a
//! command has no handler, and answer that command rather than the envelope.

use pes_proto::{Era, Framing, Packet, Title};
use pes_runtime::{Coverage, Gap, PacketBuf, Parsed, RequestKey, TitleProfile, UnhandledReply};
use pes_world::command::Message;
use pes_world::{Command, ConnId};

/// The one envelope every command of a key-value title arrives in.
///
/// Verified: `corpus/pes2013/pes2013.pcap` carries a real client's first frame
/// on this id.
const ENVELOPE: u16 = 0x0060;

/// A stand-in for a key-value title.
///
/// Not PES 2013: its real body is Blowfish-encrypted and its command set is not
/// mapped. This carries the command name in the body as plain text, which is
/// enough to exercise everything the runtime does with it and nothing more.
struct KeyValueStub;

impl KeyValueStub {
    /// What a real profile does by decrypting and reading the `msg` field.
    fn command_of(packet: &Packet) -> String {
        String::from_utf8_lossy(&packet.body).into_owned()
    }
}

impl TitleProfile for KeyValueStub {
    fn framing(&self) -> &Framing {
        &Framing::PES2013
    }

    fn variant(&self) -> Title {
        Title::Pes2013
    }

    fn describe(&self, _id: u16) -> &'static str {
        // Every command shares one id, so naming the id says nothing about the
        // command. Saying so is more useful than a name that is always the same.
        "GATE_ENVELOPE"
    }

    fn request_key(&self, packet: &Packet) -> RequestKey {
        RequestKey::Named {
            envelope: packet.id,
            command: Self::command_of(packet),
        }
    }

    fn parse(&self, conn: ConnId, packet: &Packet) -> Parsed {
        match Self::command_of(packet).as_str() {
            "CMD_DISCONNECT" => Parsed::Command(Command::Disconnected { conn }),
            _ => Parsed::Unhandled(self.request_key(packet)),
        }
    }

    fn render(&self, _message: &Message, _out: &mut PacketBuf) {}

    fn unhandled_reply(&self, key: &RequestKey) -> Option<UnhandledReply> {
        // The whole reason the key exists. Answering by envelope would send the
        // same refusal for every unknown command, and a client that asked two
        // different things would get two identical answers.
        let command = key.command()?;
        Some(UnhandledReply {
            packets: vec![(key.envelope() + 1, format!("ERR_{command}").into_bytes())],
        })
    }
}

fn packet(command: &str) -> Packet {
    Packet::new(ENVELOPE, 1, command.as_bytes().to_vec())
}

#[test]
fn a_key_value_title_dispatches_on_the_command_not_the_envelope() {
    let p = KeyValueStub;
    assert!(matches!(
        p.parse(ConnId(1), &packet("CMD_DISCONNECT")),
        Parsed::Command(Command::Disconnected { .. })
    ));
    assert!(matches!(
        p.parse(ConnId(1), &packet("CMD_GET_SVRLIST")),
        Parsed::Unhandled(_)
    ));
}

#[test]
fn an_unhandled_command_is_recorded_by_name() {
    // The failure this replaces: every unknown command recorded as "0x0060", so
    // a coverage report for a key-value title would have exactly one row however
    // many commands were missing.
    let p = KeyValueStub;
    let mut coverage = Coverage::new();
    for command in ["CMD_GET_SVRLIST", "CMD_LOGIN", "CMD_GET_SVRLIST"] {
        let pkt = packet(command);
        coverage.record(p.request_key(&pkt), &pkt.body, true, Gap::NoHandler);
    }

    assert_eq!(coverage.distinct(), 2, "two commands, not one envelope");
    assert_eq!(coverage.total(), 3);
    let names: Vec<Option<&str>> = coverage.iter().map(|(k, _)| k.command()).collect();
    assert_eq!(names, vec![Some("CMD_GET_SVRLIST"), Some("CMD_LOGIN")]);
}

#[test]
fn the_report_names_commands_for_one_era_and_ids_for_the_other() {
    let mut coverage = Coverage::new();
    coverage.record(RequestKey::Id(0x4349), &[], true, Gap::NoHandler);
    coverage.record(
        RequestKey::Named {
            envelope: ENVELOPE,
            command: "CMD_LOGIN".into(),
        },
        &[],
        true,
        Gap::NoHandler,
    );

    let report = coverage.report(|_| "SET_OWNER");
    assert!(report.contains("0x4349"), "{report}");
    assert!(report.contains("SET_OWNER"), "{report}");
    assert!(report.contains("0x0060/CMD_LOGIN"), "{report}");
    assert!(report.contains("CMD_LOGIN"), "{report}");
}

#[test]
fn a_refusal_answers_the_command_that_was_not_served() {
    let p = KeyValueStub;
    let key = p.request_key(&packet("CMD_LOGIN"));
    let reply = p.unhandled_reply(&key).expect("answerable");
    assert_eq!(reply.packets.len(), 1);
    assert_eq!(reply.packets[0].0, ENVELOPE + 1);
    assert_eq!(reply.packets[0].1, b"ERR_CMD_LOGIN");
}

#[test]
fn a_fixed_binary_title_still_keys_on_its_packet_id() {
    // The default, and the thing that must not have regressed. A title that says
    // nothing about request keys gets the packet id, which is what every profile
    // written before the split relied on.
    struct Minimal;
    impl TitleProfile for Minimal {
        fn framing(&self) -> &Framing {
            &Framing::PES6
        }
        fn variant(&self) -> Title {
            Title::Pes6
        }
        fn render(&self, _: &Message, _: &mut PacketBuf) {}
        fn parse(&self, _: ConnId, packet: &Packet) -> Parsed {
            Parsed::Unhandled(self.request_key(packet))
        }
    }
    let key = Minimal.request_key(&Packet::new(0x4349, 1, vec![]));
    assert_eq!(key, RequestKey::Id(0x4349));
    assert_eq!(key.envelope(), 0x4349);
    assert_eq!(key.command(), None);
    assert_eq!(key.to_string(), "0x4349");
}

#[test]
fn the_two_eras_are_reachable_from_the_title_a_profile_declares() {
    // A profile says which title it serves; the era follows from that rather
    // than being declared separately, so the two cannot disagree.
    assert_eq!(KeyValueStub.variant().era(), Era::KeyValue);
    assert_eq!(Title::Pes6.era(), Era::FixedBinary);
}

/// The connection loop must decode with the profile's framing, not a default.
///
/// This is a regression test for a real defect. `stateless_loop` built its
/// decoder with `Decoder::new`, which is PES6, so a PES 2013 frame failed its
/// digest under the wrong key and the loop closed the connection without a byte
/// and without a log line. Every title that shares PES6's framing hid it, which
/// is every title with a finished profile, so nothing else in the suite would
/// have caught it. It was found by pointing a real captured client frame at the
/// server and getting silence.
#[tokio::test]
async fn a_stateless_connection_decodes_with_the_profile_s_framing() {
    use pes_proto::{encode_with, Framing, DEFAULT_MAX_BODY};
    use pes_runtime::runtime::stateless_loop;
    use pes_runtime::Outbox;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let (mut client, server) = tokio::io::duplex(4096);
    let (rd, wr) = tokio::io::split(server);
    tokio::spawn(async move {
        stateless_loop(rd, wr, &KeyValueStub, DEFAULT_MAX_BODY, Outbox::default()).await;
    });

    // Framed as PES 2013, which is a different obfuscation key from PES6.
    let wire = encode_with(&Framing::PES2013, ENVELOPE, 1, b"CMD_GET_SVRLIST");
    client.write_all(&wire).await.unwrap();
    client.flush().await.unwrap();

    let mut reply = [0u8; 256];
    let n = tokio::time::timeout(std::time::Duration::from_secs(15), client.read(&mut reply))
        .await
        .expect("a frame in the profile's own framing must be answered, not dropped")
        .unwrap();

    let (packet, _) = pes_proto::decode_with(&reply[..n], &Framing::PES2013, DEFAULT_MAX_BODY)
        .expect("the reply must decode under the same framing")
        .expect("the reply must be complete");
    assert_eq!(packet.id, ENVELOPE + 1);
    assert_eq!(packet.body, b"ERR_CMD_GET_SVRLIST");
}

/// The other half: a frame in the wrong framing is refused, and says so.
///
/// The refusal is the correct outcome; the silence was the defect. A client that
/// gets no answer and no log line has nothing to go on, which is exactly how the
/// bug above survived.
#[tokio::test]
async fn a_frame_in_the_wrong_framing_closes_the_connection() {
    use pes_proto::{encode_with, Framing, DEFAULT_MAX_BODY};
    use pes_runtime::runtime::stateless_loop;
    use pes_runtime::Outbox;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let (mut client, server) = tokio::io::duplex(4096);
    let (rd, wr) = tokio::io::split(server);
    tokio::spawn(async move {
        stateless_loop(rd, wr, &KeyValueStub, DEFAULT_MAX_BODY, Outbox::default()).await;
    });

    let wire = encode_with(&Framing::PES6, ENVELOPE, 1, b"CMD_GET_SVRLIST");
    client.write_all(&wire).await.unwrap();
    client.flush().await.unwrap();

    let mut reply = [0u8; 256];
    let n = tokio::time::timeout(std::time::Duration::from_secs(15), client.read(&mut reply))
        .await
        .expect("the loop must close rather than hang")
        .unwrap();
    assert_eq!(n, 0, "a frame that fails its digest gets no reply");
}

/// Parses every frame as the client's goodbye.
struct SaysGoodbye;

impl TitleProfile for SaysGoodbye {
    fn framing(&self) -> &pes_proto::Framing {
        &pes_proto::Framing::PES6
    }
    fn variant(&self) -> pes_proto::Title {
        pes_proto::Title::Pes6
    }
    fn parse(&self, conn: ConnId, _: &pes_proto::Packet) -> Parsed {
        Parsed::Command(pes_world::Command::Disconnected { conn })
    }
    fn render(&self, _: &pes_world::command::Message, _: &mut pes_runtime::PacketBuf) {}
    fn unhandled_reply(
        &self,
        key: &pes_runtime::RequestKey,
    ) -> Option<pes_runtime::UnhandledReply> {
        Some(pes_runtime::UnhandledReply::default_for(key.envelope()))
    }
}

/// PES6 sends `0x0003` on its news service just before closing it. A stateless
/// listener must not answer it as an unknown command.
#[test]
fn a_stateless_listener_does_not_answer_the_client_s_goodbye() {
    use pes_proto::{encode_with, Framing, DEFAULT_MAX_BODY};
    use pes_runtime::runtime::stateless_loop;
    use pes_runtime::Outbox;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let wire = rt.block_on(async {
        let (mut client, server) = tokio::io::duplex(1 << 16);
        client
            .write_all(&encode_with(&Framing::PES6, 0x0003, 1, &[2]))
            .await
            .unwrap();
        client.shutdown().await.unwrap();
        let (rd, wr) = tokio::io::split(server);
        stateless_loop(rd, wr, &SaysGoodbye, DEFAULT_MAX_BODY, Outbox::default()).await;
        let mut wire = Vec::new();
        client.read_to_end(&mut wire).await.unwrap();
        wire
    });
    assert!(wire.is_empty(), "answered with {wire:02x?}");
}
