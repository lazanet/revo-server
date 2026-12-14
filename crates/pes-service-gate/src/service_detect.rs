//! Telling the titles of one shared service port apart, per connection.
//!
//! Account, menu, lobby and chat are ports the gate hands to the client in its
//! server list, so every title can be handed the same one. A shared port reads
//! the connection's first frame and asks, in order:
//!
//! 1. **The frame itself** (READ and OBSERVED). The fixed-binary titles (PES5,
//!    WE9, WE9 LE, PES6, WE2007, PES 2008, PES 2009) frame with XOR key
//!    `a6 77 95 7c`; every key-value title (PES 2010 to PES 2021) with
//!    `5b 9f 2e 64`. Both carry an MD5 digest, so only the right key decodes a
//!    frame, and a wrong one fails the digest (`pes_proto::identify` records
//!    the same property). Inside a key-value frame the body names its
//!    generation: ASCII `key=value` text for PES 2010 to PES 2013, an inflated
//!    JSON object for PES 2014, MessagePack for PES 2015 to PES 2021
//!    (`pes_era_keyvalue::envelope::BodyFormat`). PES 2014 is the only JSON
//!    title, so its frame names it outright.
//! 2. **The address's earlier gate connection** ([`Source::Gate`]). Every gate
//!    port belongs to one title (or to a group that identifies its
//!    connections), so a connection to one tells the title of the address's
//!    next connections, for [`DetectConfig::session`]. A shared service port
//!    refreshes that note each time it uses it.
//! 3. **A default**, with the reason logged.
//!
//! What no frame field separates: PES5 from WE9 from PES6 from WE2007 (the
//! login credential is a hash of the CD key and no title constant sits in the
//! first requests), PES 2010 from PES 2013, and PES 2015 or PES 2016 from PES
//! 2017 to PES 2021. For those the earlier gate connection decides, and two
//! players on one address playing two titles of the same set inside
//! [`DetectConfig::adjacent`] of each other's gate connection are a race that
//! takes the most recent title. PES 2017 to PES 2021 need none of this: they put every
//! context on their gate port.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pes_proto::{codec, kv, kv2021, Era, Framing, LoginCipher, Title};

use crate::gate_detect::{decide, Basis, DetectConfig, Group, Sightings, Tracked, Verdict};

/// The largest first frame read.
pub const MAX_FIRST_FRAME: usize = 4096;

/// Which framing key the first frame decoded under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameKind {
    /// PES5 to PES 2009: key `a6 77 95 7c`.
    FixedBinary,
    /// PES 2010 to PES 2021: key `5b 9f 2e 64`.
    KeyValue,
}

/// How a key-value frame's body is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyKind {
    /// ASCII `key=value`: PES 2010 to PES 2013.
    Text,
    /// A JSON object: PES 2014.
    Json,
    /// MessagePack: PES 2015 to PES 2021.
    MessagePack,
}

/// The opening frame of a connection, reduced to what separates titles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirstFrame {
    pub kind: FrameKind,
    pub id: u16,
    /// `None` for a fixed-binary frame, and for a key-value frame whose body
    /// did not read.
    pub body: Option<BodyKind>,
}

impl FirstFrame {
    /// Whether `title` writes frames like this one.
    pub fn admits(&self, title: Title) -> bool {
        match (title.era(), self.kind) {
            (Era::FixedBinary, FrameKind::FixedBinary) => title != Title::Mgo2,
            (Era::KeyValue, FrameKind::KeyValue) => self
                .body
                .is_none_or(|body| body_kind_of(title) == Some(body)),
            _ => false,
        }
    }

    /// A short name for a log line.
    pub fn describe(&self) -> String {
        match (self.kind, self.body) {
            (FrameKind::FixedBinary, _) => format!("fixed-binary frame {:#06x}", self.id),
            (FrameKind::KeyValue, Some(body)) => {
                format!("key-value {body:?} frame {:#06x}", self.id)
            }
            (FrameKind::KeyValue, None) => format!("key-value frame {:#06x}", self.id),
        }
    }
}

/// The body format a key-value title writes. `None` for a fixed-binary title.
///
/// Mirrors `pes_era_keyvalue::envelope::BodyFormat::of`; `crates/pes-server`
/// has a test that the two agree for every title.
pub fn body_kind_of(title: Title) -> Option<BodyKind> {
    if title.era() != Era::KeyValue {
        return None;
    }
    Some(match title {
        Title::Pes2014 => BodyKind::Json,
        Title::Pes2015
        | Title::Pes2016
        | Title::Pes2017
        | Title::Pes2018
        | Title::Pes2019
        | Title::Pes2020
        | Title::Pes2021 => BodyKind::MessagePack,
        _ => BodyKind::Text,
    })
}

/// What the bytes received so far amount to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FramePeek {
    /// A frame has started and has not finished arriving.
    NeedMore,
    Frame(FirstFrame),
    /// Bytes that decode under neither key.
    Unreadable,
}

/// Read the first frame out of the start of a connection.
pub fn read_first_frame(bytes: &[u8]) -> FramePeek {
    let fixed = codec::decode_with(bytes, &Framing::PES6, MAX_FIRST_FRAME);
    let keyvalue = codec::decode_with(bytes, &Framing::PES2013, MAX_FIRST_FRAME);
    match (fixed, keyvalue) {
        (Ok(Some((packet, _))), _) => FramePeek::Frame(FirstFrame {
            kind: FrameKind::FixedBinary,
            id: packet.id,
            body: None,
        }),
        (_, Ok(Some((packet, _)))) => FramePeek::Frame(FirstFrame {
            kind: FrameKind::KeyValue,
            id: packet.id,
            body: body_kind(&packet.body),
        }),
        // Under the wrong key a header reads as noise, and noise can still
        // describe a body that has not arrived. Wait while either might.
        (Ok(None), _) | (_, Ok(None)) => FramePeek::NeedMore,
        (Err(_), Err(_)) => FramePeek::Unreadable,
    }
}

fn body_kind(body: &[u8]) -> Option<BodyKind> {
    let mut plain = body.to_vec();
    LoginCipher::pes2013_shared().decrypt(&mut plain).ok()?;
    let (payload, _flag) = kv2021::unwrap_body(&plain).ok()?;
    match *payload.first()? {
        b'{' => Some(BodyKind::Json),
        0x80..=0x8f | 0xde | 0xdf => Some(BodyKind::MessagePack),
        _ => kv::KvMessage::unwrap_body(&plain)
            .ok()
            .map(|_| BodyKind::Text),
    }
}

/// A shared service port: the titles that dial it, the evidence store and the
/// timings.
#[derive(Debug, Clone)]
pub struct SharedService {
    pub group: Group,
    pub config: DetectConfig,
    pub sightings: Arc<Sightings>,
}

impl SharedService {
    /// Decide and remember. `first` is what the connection opened with.
    pub fn identify(&self, address: IpAddr, first: Option<&FirstFrame>) -> Verdict {
        self.identify_tracked(address, first).0
    }

    /// As [`SharedService::identify`], and when the verdict is evidence, the
    /// guard that keeps the note alive while the connection is open.
    pub fn identify_tracked(
        &self,
        address: IpAddr,
        first: Option<&FirstFrame>,
    ) -> (Verdict, Option<Tracked>) {
        let verdict = self.decide(address, first, Instant::now());
        let guard = verdict
            .is_evidence()
            .then(|| self.sightings.track(address, verdict.title));
        (verdict, guard)
    }

    /// As [`SharedService::identify`], at a given moment and without remembering the verdict.
    pub fn decide(&self, address: IpAddr, first: Option<&FirstFrame>, now: Instant) -> Verdict {
        let mut group = self.group.clone();
        let mut note = String::new();
        if let Some(frame) = first {
            let admitted: Vec<Title> = group
                .titles
                .iter()
                .copied()
                .filter(|t| frame.admits(*t))
                .collect();
            match admitted.as_slice() {
                [] => note = format!("{} fits no title of this port; ", frame.describe()),
                [only] => {
                    return Verdict {
                        title: *only,
                        basis: Basis::Frame,
                    };
                }
                _ => group.titles = admitted,
            }
        }
        let mut verdict = decide(&group, &self.config, None, address, &self.sightings, now);
        if let Basis::Default(reason) = &mut verdict.basis {
            *reason = format!(
                "{note}{}",
                reason.replace(
                    "no build in the first request",
                    "the frame does not name a title"
                )
            );
        }
        verdict
    }
}

/// Wait for the first frame on `sock` without consuming it, so the
/// connection's reader still sees every byte.
#[cfg(feature = "listener")]
pub async fn peek_first_frame(sock: &tokio::net::TcpStream, wait: Duration) -> Option<FirstFrame> {
    let deadline = tokio::time::Instant::now() + wait;
    let mut buf = vec![0u8; MAX_FIRST_FRAME + 64];
    let mut seen = 0usize;
    loop {
        let n = match tokio::time::timeout_at(deadline, sock.peek(&mut buf)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => return None,
            Ok(Ok(n)) => n,
        };
        match read_first_frame(&buf[..n]) {
            FramePeek::Frame(frame) => return Some(frame),
            FramePeek::Unreadable => return None,
            FramePeek::NeedMore => {}
        }
        if n >= buf.len() {
            return None;
        }
        // `peek` returns at once while unread bytes sit in the buffer, so a
        // frame still arriving is waited for by sleeping, not by peeking.
        if n == seen {
            tokio::time::sleep_until(
                (tokio::time::Instant::now() + Duration::from_millis(5)).min(deadline),
            )
            .await;
        }
        seen = n;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate_detect::{Sightings, Source};
    use pes_proto::KvMessage;

    fn ip(last: u8) -> IpAddr {
        IpAddr::from([192, 0, 2, last])
    }

    fn fixed_frame(id: u16) -> Vec<u8> {
        codec::encode_with(&Framing::PES6, id, 1, &[0u8; 16])
    }

    fn message() -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text("msgid", "CMD_GET_CHALLENGECODE");
        m.set_num("rqid", 1);
        m.set_text("svrtype", "ACCOUNT");
        m
    }

    fn keyvalue_frame(body: BodyKind) -> Vec<u8> {
        let mut m = message();
        let mut bytes = match body {
            BodyKind::Text => {
                let mut t = KvMessage::new();
                t.set_text("msg", "CMD_LOGIN");
                t.set_num("rqid", 1);
                t.set_text("svrtype", "ACCOUNT");
                t.to_inner_body(0)
            }
            BodyKind::Json => kv2021::encode_body_json(&m),
            BodyKind::MessagePack => {
                m.set_text("lang", "US");
                kv2021::encode_body(&m)
            }
        };
        LoginCipher::pes2013_shared()
            .encrypt(&mut bytes)
            .expect("block aligned");
        codec::encode_with(&Framing::PES2013, 0x0060, 1, &bytes)
    }

    fn frame(bytes: &[u8]) -> FirstFrame {
        match read_first_frame(bytes) {
            FramePeek::Frame(f) => f,
            other => panic!("{other:?}"),
        }
    }

    fn service(titles: &[Title]) -> SharedService {
        SharedService {
            group: Group {
                titles: titles.to_vec(),
                default: titles[0],
            },
            config: DetectConfig::default(),
            sightings: Arc::default(),
        }
    }

    const EVERY_ERA: [Title; 9] = [
        Title::Pes5,
        Title::Pes6,
        Title::Pes2009,
        Title::Pes2010,
        Title::Pes2012,
        Title::Pes2013,
        Title::Pes2014,
        Title::Pes2015,
        Title::Pes2021,
    ];

    #[test]
    fn a_frame_names_its_framing_and_body() {
        assert_eq!(frame(&fixed_frame(0x3001)).kind, FrameKind::FixedBinary);
        assert_eq!(frame(&fixed_frame(0x3001)).body, None);
        for body in [BodyKind::Text, BodyKind::Json, BodyKind::MessagePack] {
            let f = frame(&keyvalue_frame(body));
            assert_eq!((f.kind, f.body), (FrameKind::KeyValue, Some(body)));
        }
    }

    #[test]
    fn a_partial_frame_waits_and_noise_is_unreadable() {
        let f = keyvalue_frame(BodyKind::MessagePack);
        assert_eq!(read_first_frame(&f[..5]), FramePeek::NeedMore);
        assert_eq!(read_first_frame(&f[..f.len() - 1]), FramePeek::NeedMore);
        let p = fixed_frame(0x3001);
        assert_eq!(read_first_frame(&p[..p.len() - 1]), FramePeek::NeedMore);
        assert_eq!(
            read_first_frame(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n"),
            FramePeek::Unreadable
        );
    }

    #[test]
    fn the_fixed_binary_era_is_told_from_the_key_value_era_by_the_frame_alone() {
        let s = service(&EVERY_ERA);
        let fixed = s.identify(ip(1), Some(&frame(&fixed_frame(0x3003))));
        assert!(
            EVERY_ERA[..3].contains(&fixed.title) && fixed.basis != Basis::Frame,
            "{fixed:?}"
        );
        let kv = s.identify(ip(2), Some(&frame(&keyvalue_frame(BodyKind::Text))));
        assert!(EVERY_ERA[3..6].contains(&kv.title), "{kv:?}");
    }

    #[test]
    fn pes2014_is_the_only_json_title_so_its_frame_names_it() {
        let v = service(&EVERY_ERA).identify(ip(3), Some(&frame(&keyvalue_frame(BodyKind::Json))));
        assert_eq!((v.title, v.basis), (Title::Pes2014, Basis::Frame));
    }

    #[test]
    fn a_messagepack_frame_leaves_pes2015_to_pes2021_to_the_gate_connection() {
        let s = service(&[Title::Pes2013, Title::Pes2015, Title::Pes2016]);
        let f = frame(&keyvalue_frame(BodyKind::MessagePack));
        // Nothing seen from the address: the default of the admitted titles.
        let v = s.identify(ip(4), Some(&f));
        assert_eq!(v.title, Title::Pes2015);
        assert!(matches!(v.basis, Basis::Default(_)), "{v:?}");
        // The address's gate connection was PES 2016: that is the answer, and
        // it stays the answer for the next connection.
        s.sightings
            .record(ip(5), Title::Pes2016, Source::Gate, Instant::now());
        for _ in 0..2 {
            let v = s.identify(ip(5), Some(&f));
            assert_eq!((v.title, v.basis), (Title::Pes2016, Basis::Session));
        }
    }

    #[test]
    fn fixed_binary_titles_on_one_address_follow_their_own_gate() {
        let fixed = [Title::Pes5, Title::We9, Title::Pes6, Title::Pes2009];
        let s = service(&fixed);
        let f = frame(&fixed_frame(0x3003));
        for (last, title) in [(6, Title::We9), (7, Title::Pes2009), (8, Title::Pes6)] {
            s.sightings
                .record(ip(last), title, Source::Gate, Instant::now());
            assert_eq!(s.identify(ip(last), Some(&f)).title, title);
        }
    }

    #[test]
    fn two_titles_of_one_set_from_one_address_take_the_most_recent() {
        let s = service(&[Title::Pes5, Title::Pes6]);
        let f = frame(&fixed_frame(0x3003));
        let now = Instant::now();
        s.sightings.record(
            ip(9),
            Title::Pes5,
            Source::Gate,
            now - Duration::from_secs(60),
        );
        s.sightings.record(
            ip(9),
            Title::Pes6,
            Source::Gate,
            now - Duration::from_secs(40),
        );
        let v = s.identify(ip(9), Some(&f));
        assert_eq!(v.title, Title::Pes6, "the most recent, not the default");
        assert!(
            matches!(&v.basis, Basis::Default(r) if r.contains("race")),
            "{v:?}"
        );
    }

    /// OBSERVED race (full layout, one source address): PES 2012 clients had
    /// exited, then PES 2011's account and menu connections were served as the
    /// default, PES 2010, and quick match failed.
    #[test]
    fn pes2011_after_pes2012_from_one_address_is_pes2011() {
        let s = service(&[
            Title::Pes2010,
            Title::Pes2011,
            Title::Pes2012,
            Title::Pes2013,
        ]);
        let f = frame(&keyvalue_frame(BodyKind::Text));
        let a = ip(11);
        // PES 2012 dialed its own gate port and its services, then exited.
        drop(s.sightings.track(a, Title::Pes2012));
        // PES 2011 dials its own gate port; its services follow.
        let _gate = s.sightings.track(a, Title::Pes2011);
        let now = Instant::now();
        let soon = s.decide(a, Some(&f), now + Duration::from_secs(20));
        assert_eq!(soon.title, Title::Pes2011, "{soon:?}");
        let later = s.decide(a, Some(&f), now + Duration::from_secs(400));
        assert_eq!((later.title, later.basis), (Title::Pes2011, Basis::Session));
    }

    /// OBSERVED frame (PES 2013 account and menu connections, frame 0x0060,
    /// key-value text body) from an address with no gate connection on record:
    /// the answer is a title that writes that frame, the newest one, not the
    /// port's MessagePack default and not the oldest text title.
    #[test]
    fn a_text_frame_with_no_gate_on_record_takes_the_newest_text_title() {
        let s = service(&[
            Title::Pes2015,
            Title::Pes2010,
            Title::Pes2011,
            Title::Pes2012,
            Title::Pes2013,
            Title::Pes2014,
        ]);
        let v = s.identify(ip(13), Some(&frame(&keyvalue_frame(BodyKind::Text))));
        assert_eq!(v.title, Title::Pes2013, "{v:?}");
        s.sightings
            .record(ip(14), Title::Pes2011, Source::Gate, Instant::now());
        let v = s.identify(ip(14), Some(&frame(&keyvalue_frame(BodyKind::Text))));
        assert_eq!((v.title, v.basis), (Title::Pes2011, Basis::Session));
    }

    #[test]
    fn a_frame_no_title_of_the_port_writes_is_reported_and_defaulted() {
        let s = service(&[Title::Pes5, Title::Pes6]);
        let v = s.identify(ip(10), Some(&frame(&keyvalue_frame(BodyKind::Text))));
        assert_eq!(v.title, Title::Pes5);
        assert!(
            matches!(&v.basis, Basis::Default(r) if r.contains("fits no title")),
            "{v:?}"
        );
    }

    #[test]
    fn a_connection_with_no_frame_takes_the_session_or_the_default() {
        let s = service(&EVERY_ERA);
        let v = s.identify(ip(11), None);
        assert!(matches!(v.basis, Basis::Default(_)));
        s.sightings
            .record(ip(12), Title::Pes2012, Source::Gate, Instant::now());
        assert_eq!(s.identify(ip(12), None).title, Title::Pes2012);
    }

    /// A store shared by two "runs" of the server, standing in for the
    /// database file.
    #[derive(Clone, Default)]
    struct MemStore(Arc<std::sync::Mutex<Vec<crate::gate_detect::StoredSighting>>>);

    impl crate::gate_detect::SightingStore for MemStore {
        fn save(&mut self, row: &crate::gate_detect::StoredSighting) {
            let mut all = self.0.lock().unwrap();
            all.retain(|r| (r.address, r.title) != (row.address, row.title));
            all.push(row.clone());
        }
        fn load_since(&mut self, since: i64) -> Vec<crate::gate_detect::StoredSighting> {
            let all = self.0.lock().unwrap();
            all.iter()
                .filter(|r| r.gate_at.max(r.http_at).is_some_and(|t| t >= since))
                .cloned()
                .collect()
        }
    }

    fn restarted(store: &MemStore, titles: &[Title]) -> SharedService {
        SharedService {
            group: Group {
                titles: titles.to_vec(),
                default: titles[0],
            },
            config: DetectConfig::default(),
            sightings: Sightings::persistent(store.clone(), DetectConfig::default().session),
        }
    }

    /// A client past its gate step reconnects to a service port after the
    /// server restarts. Its frame names no title (OBSERVED for PES 2010 to
    /// PES 2013), so the sighting the first run stored is the only evidence.
    #[test]
    fn a_title_is_still_identified_after_a_restart() {
        let text = [
            Title::Pes2010,
            Title::Pes2011,
            Title::Pes2012,
            Title::Pes2013,
        ];
        let f = frame(&keyvalue_frame(BodyKind::Text));
        for (n, title) in text.into_iter().enumerate() {
            let store = MemStore::default();
            let first = restarted(&store, &text);
            let a = ip(100 + n as u8);
            // The gate connection and a service connection, then the server stops.
            let gate = first.sightings.track(a, title);
            drop(gate);
            first.sightings.flush();
            drop(first);

            let second = restarted(&store, &text);
            let v = second.decide(a, Some(&f), Instant::now());
            assert_eq!((v.title, v.basis), (title, Basis::Session), "{title:?}");
            // Past the closed-connection grace: the restart closed every
            // connection, and the client may take longer than that to return.
            let later = second.decide(a, Some(&f), Instant::now() + Duration::from_secs(900));
            assert_eq!(later.title, title, "{title:?} after 15 minutes");
            // Past the session window the note is gone, as without a restart.
            let gone = second.decide(a, Some(&f), Instant::now() + Duration::from_secs(1900));
            assert!(matches!(gone.basis, Basis::Default(_)), "{gone:?}");
        }
    }

    #[test]
    fn the_other_shared_groups_survive_a_restart_too() {
        let gate_group = [
            Title::Pes2017,
            Title::Pes2018,
            Title::Pes2019,
            Title::Pes2021,
        ];
        let pair = [Title::Pes2015, Title::Pes2016];
        let f = frame(&keyvalue_frame(BodyKind::MessagePack));
        for (n, (group, title)) in [
            (&pair[..], Title::Pes2016),
            (&gate_group[..], Title::Pes2019),
        ]
        .into_iter()
        .enumerate()
        {
            let store = MemStore::default();
            let first = restarted(&store, group);
            let a = ip(120 + n as u8);
            drop(first.sightings.track(a, title));
            first.sightings.flush();
            let second = restarted(&store, group);
            assert_eq!(second.decide(a, Some(&f), Instant::now()).title, title);
        }
        // PES 2014 is the only JSON title; its frame names it with no store.
    }

    #[test]
    fn two_titles_on_one_address_keep_the_most_recent_after_a_restart() {
        let text = [Title::Pes2011, Title::Pes2012];
        let f = frame(&keyvalue_frame(BodyKind::Text));
        let store = MemStore::default();
        let first = restarted(&store, &text);
        let a = ip(140);
        drop(first.sightings.track(a, Title::Pes2012));
        std::thread::sleep(Duration::from_millis(1100));
        let live = first.sightings.track(a, Title::Pes2011);
        first.sightings.flush();
        drop(live);
        let second = restarted(&store, &text);
        assert_eq!(
            second.decide(a, Some(&f), Instant::now()).title,
            Title::Pes2011
        );
    }
}
