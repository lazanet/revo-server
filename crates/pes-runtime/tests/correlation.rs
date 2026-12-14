//! Replies that correlate to requests, and the bug that rule prevents.
//!
//! The key-value era has one packet id for everything, so a client matches a
//! reply to its request by the `rqid` it sent. Its `CMD_WATCH_*` commands are
//! sent once and left outstanding, and the server answers them whenever the event
//! happens - so the server has to remember, per connection, which `rqid` each
//! was sent under.
//!
//! The tempting shortcut is to echo the `rqid` of whichever request caused the
//! event. What that does (inferred, observed live elsewhere): a joining
//! player's `rqid=11` reached the room owner, where 11 was the owner's own outstanding member-list
//! request, and the owner's connection dropped. These tests are what stop this
//! project shipping the same thing.

use pes_proto::{Framing, Packet, Title};
use pes_runtime::parked::{Correlation, Park, Parked, UNCORRELATED};
use pes_runtime::{Dispatcher, PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Effect, Message};
use pes_world::ConnId;

/// The unsolicited value, which the client handles without incident where
/// echoing someone else's number did not (inferred).
const UNSOLICITED: Correlation = 0;

const WATCH: &str = "CMD_WATCH_ROOMPLAYERLIST";

/// A stand-in that correlates the way the key-value era does.
///
/// The body is the correlation value in plain text, so a test can read what a
/// recipient was sent without decrypting anything.
#[derive(Debug)]
struct CorrelatingStub;

impl TitleProfile for CorrelatingStub {
    fn framing(&self) -> &Framing {
        &Framing::PES2013
    }

    fn variant(&self) -> Title {
        Title::Pes2013
    }

    fn park(&self, packet: &Packet) -> Option<Park> {
        // A real profile decrypts and reads `msg` and `rqid`. This carries them
        // as `command:rqid` so the test stays about correlation.
        let text = String::from_utf8_lossy(&packet.body).into_owned();
        let (command, rqid) = text.split_once(':')?;
        Some(Park {
            command: command.to_string(),
            correlation: rqid.parse().ok()?,
        })
    }

    fn correlation(&self, parked: &Parked, _message: &Message) -> Correlation {
        parked.get(WATCH).unwrap_or(UNSOLICITED)
    }

    fn render_with(&self, correlation: Correlation, _message: &Message, out: &mut PacketBuf) {
        out.push(0x0060, correlation.to_string().as_bytes());
    }

    fn render(&self, _message: &Message, _out: &mut PacketBuf) {
        unreachable!("render_with is what the dispatcher calls");
    }

    fn parse(&self, _conn: ConnId, packet: &Packet) -> Parsed {
        Parsed::Unhandled(self.request_key(packet))
    }
}

fn park(command: &str, rqid: i64) -> Packet {
    Packet::new(0x0060, 1, format!("{command}:{rqid}").into_bytes())
}

/// Read back what a connection was actually sent, undoing the obfuscation.
fn sent_to(dispatcher: &Dispatcher, conn: ConnId) -> Vec<String> {
    let outbox = dispatcher.outbox(conn).expect("registered");
    let mut wire = outbox.ready().unwrap_or_default().to_vec();
    for (i, byte) in wire.iter_mut().enumerate() {
        *byte ^= Framing::PES2013.key[i % 4];
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at + 24 <= wire.len() {
        let len = u16::from_be_bytes([wire[at + 2], wire[at + 3]]) as usize;
        out.push(String::from_utf8_lossy(&wire[at + 24..at + 24 + len]).into_owned());
        at += 24 + len;
    }
    out
}

/// Any message at all. The stub renders the correlation value and ignores the
/// message, so which one this is does not matter.
fn ping() -> Message {
    Message::ProfileList(Vec::new())
}

fn dispatcher() -> Dispatcher {
    Dispatcher::new(CorrelatingStub)
}

/// The bug, stated as a test. Two connections park the same watch under
/// different numbers; a broadcast must give each its own.
#[test]
fn two_connections_get_their_own_parked_number_not_each_others() {
    let mut d = dispatcher();
    let joiner = ConnId(1);
    let owner = ConnId(2);
    d.register_as(joiner, Title::Pes2013);
    d.register_as(owner, Title::Pes2013);

    // The exact numbers from the recorded incident.
    d.park(joiner, CorrelatingStub.park(&park(WATCH, 11)).unwrap());
    d.park(owner, CorrelatingStub.park(&park(WATCH, 4)).unwrap());

    d.apply(&[Effect::Broadcast {
        conns: vec![joiner, owner],
        message: ping(),
    }]);

    assert_eq!(sent_to(&d, joiner), ["11"], "the joiner's own number");
    assert_eq!(
        sent_to(&d, owner),
        ["4"],
        "the owner's own, not the joiner's"
    );
}

/// A connection with nothing parked gets the title's unsolicited value. The
/// client arms a watch only when its screen changes, so most connections have
/// none for most of their life and delivery cannot depend on one.
#[test]
fn a_connection_with_nothing_parked_gets_the_unsolicited_value() {
    let mut d = dispatcher();
    let conn = ConnId(1);
    d.register_as(conn, Title::Pes2013);
    d.apply(&[Effect::Send {
        conn,
        message: ping(),
    }]);
    assert_eq!(sent_to(&d, conn), ["0"]);
}

/// The performance property. Recipients needing the same value share one
/// obfuscated body; only a genuinely different value costs a second render.
#[test]
fn recipients_needing_the_same_value_are_one_group() {
    let mut d = dispatcher();
    let conns: Vec<ConnId> = (1..=5).map(ConnId).collect();
    for conn in &conns {
        d.register_as(*conn, Title::Pes2013);
    }
    // Four have nothing parked; one has parked under 7.
    d.park(conns[4], CorrelatingStub.park(&park(WATCH, 7)).unwrap());

    d.apply(&[Effect::Broadcast {
        conns: conns.clone(),
        message: ping(),
    }]);

    for conn in &conns[..4] {
        assert_eq!(sent_to(&d, *conn), ["0"], "the common group");
    }
    assert_eq!(sent_to(&d, conns[4]), ["7"], "its own group");
}

/// Re-arming replaces the outstanding request, because the client is waiting on
/// the new one.
#[test]
fn re_arming_a_watch_changes_which_request_a_push_answers() {
    let mut d = dispatcher();
    let conn = ConnId(1);
    d.register_as(conn, Title::Pes2013);
    d.park(conn, CorrelatingStub.park(&park(WATCH, 3)).unwrap());
    d.park(conn, CorrelatingStub.park(&park(WATCH, 8)).unwrap());
    d.apply(&[Effect::Send {
        conn,
        message: ping(),
    }]);
    assert_eq!(sent_to(&d, conn), ["8"]);
}

/// A reconnecting client must not inherit what the previous connection parked.
#[test]
fn a_disconnect_forgets_what_that_connection_had_outstanding() {
    let mut d = dispatcher();
    let conn = ConnId(1);
    d.register_as(conn, Title::Pes2013);
    d.park(conn, CorrelatingStub.park(&park(WATCH, 12)).unwrap());
    assert!(d.parked_for(conn).is_some());

    d.remove(conn);
    assert!(
        d.parked_for(conn).is_none(),
        "stale state would outlive the socket"
    );

    d.register_as(conn, Title::Pes2013);
    d.apply(&[Effect::Send {
        conn,
        message: ping(),
    }]);
    assert_eq!(
        sent_to(&d, conn),
        ["0"],
        "a fresh connection has nothing parked"
    );
}

/// A title that does not correlate is unaffected: one value for everyone, so one
/// group, so the body sharing this project relies on is unchanged.
#[test]
fn a_title_that_does_not_correlate_pays_nothing() {
    assert_eq!(UNCORRELATED, 0);
    // The default implementation ignores both arguments, so every recipient of a
    // fixed-binary broadcast lands in the same group whatever they parked.
    #[derive(Debug)]
    struct Plain;
    impl TitleProfile for Plain {
        fn framing(&self) -> &Framing {
            &Framing::PES6
        }
        fn variant(&self) -> Title {
            Title::Pes6
        }
        fn render(&self, _m: &Message, out: &mut PacketBuf) {
            out.push(0x1234, b"same");
        }
        fn parse(&self, _c: ConnId, p: &Packet) -> Parsed {
            Parsed::Unhandled(self.request_key(p))
        }
    }
    let mut parked = Parked::new();
    parked.park(WATCH, 99);
    assert_eq!(Plain.correlation(&parked, &ping()), UNCORRELATED);
    assert_eq!(Plain.park(&park(WATCH, 99)), None, "nothing to remember");
}
