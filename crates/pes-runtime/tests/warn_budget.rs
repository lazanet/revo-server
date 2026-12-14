//! How often one connection can make a stateless listener warn.
//!
//! Its own test binary because it counts warnings through a thread-scoped
//! subscriber, and tracing caches whether a call site is enabled process-wide:
//! another test hitting the same call site on another thread at the same moment
//! can leave it cached as disabled, and the count comes out short.

use pes_proto::{Framing, Packet, Title};
use pes_runtime::{PacketBuf, Parsed, RequestKey, TitleProfile, UnhandledReply};
use pes_world::command::Message;
use pes_world::ConnId;

const ENVELOPE: u16 = 0x0060;

/// Names each command by its body and serves none of them.
struct ServesNothing;

impl TitleProfile for ServesNothing {
    fn framing(&self) -> &Framing {
        &Framing::PES2013
    }
    fn variant(&self) -> Title {
        Title::Pes2013
    }
    fn request_key(&self, packet: &Packet) -> RequestKey {
        RequestKey::Named {
            envelope: packet.id,
            command: String::from_utf8_lossy(&packet.body).into_owned(),
        }
    }
    fn parse(&self, _: ConnId, packet: &Packet) -> Parsed {
        Parsed::Unhandled(self.request_key(packet))
    }
    fn render(&self, _: &Message, _: &mut PacketBuf) {}
    fn unhandled_reply(&self, key: &RequestKey) -> Option<UnhandledReply> {
        Some(UnhandledReply {
            packets: vec![(key.envelope() + 1, b"ERR".to_vec())],
        })
    }
}

/// Counts the warnings raised on this thread while it is the default.
struct CountWarnings(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl tracing::Subscriber for CountWarnings {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        if *event.metadata().level() == tracing::Level::WARN {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// A stateless connection sending command after command that nothing serves
/// has every one refused, and is warned about for its first few and once more
/// to say the rest are suppressed.
#[test]
fn a_stateless_connection_s_unserved_commands_warn_a_bounded_number_of_times() {
    use pes_proto::{encode_with, Framing, DEFAULT_MAX_BODY};
    use pes_runtime::runtime::stateless_loop;
    use pes_runtime::warn_budget::PER_CONNECTION;
    use pes_runtime::Outbox;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const FRAMES: usize = 500;
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let replies = tracing::subscriber::with_default(CountWarnings(count.clone()), || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let (mut client, server) = tokio::io::duplex(1 << 20);
            for i in 0..FRAMES {
                let command = format!("CMD_UNKNOWN_{i}");
                client
                    .write_all(&encode_with(
                        &Framing::PES2013,
                        ENVELOPE,
                        1,
                        command.as_bytes(),
                    ))
                    .await
                    .unwrap();
            }
            client.shutdown().await.unwrap();
            let (rd, wr) = tokio::io::split(server);
            stateless_loop(rd, wr, &ServesNothing, DEFAULT_MAX_BODY, Outbox::default()).await;
            let mut wire = Vec::new();
            client.read_to_end(&mut wire).await.unwrap();
            let mut replies = 0;
            let mut at = 0;
            while let Some((_, used)) =
                pes_proto::decode_with(&wire[at..], &Framing::PES2013, DEFAULT_MAX_BODY).unwrap()
            {
                replies += 1;
                at += used;
            }
            replies
        })
    });
    assert_eq!(replies, FRAMES, "every command is still refused");
    assert_eq!(
        count.load(std::sync::atomic::Ordering::Relaxed),
        PER_CONNECTION as usize + 1
    );
}
