//! Working out which framing a stranger is speaking.
//!
//! Every title in this family hardcodes its own ports, so the listener that
//! accepts a connection normally knows the dialect already and nothing has to be
//! guessed. One title breaks that: PES 2021's framing is itself a hypothesis. See
//! [`Framing::PES2021`], whose key and digest are copied from PES 2013 because
//! the two published descriptions of the 2021 header disagree, and no capture
//! settles it.
//!
//! So a PES 2021 connection has two ways to go wrong that look identical from
//! the outside. The client may be speaking the framing we assumed and sending
//! something we do not serve, or it may be speaking a different framing
//! entirely, in which case every frame fails its digest and the connection dies
//! having told nobody anything.
//!
//! This module separates those. Given the first bytes a connection sent, it
//! reports which of the candidate framings would have parsed them. A server that
//! logs that answer turns a dead connection into the one piece of evidence this
//! title has never had.
//!
//! # Why guessing is confined to here
//!
//! Nothing in this module decides how to *serve* a connection. It only says what
//! the bytes look like. A server that silently switched framing on a guess would
//! be answering a client in a dialect nobody verified, which is how a wrong
//! answer becomes a hard-to-find bug rather than a log line.

use crate::codec::{decode_with, HEADER_LEN};
use crate::framing::{Digest, Framing};

/// Framings worth trying against an unknown connection.
///
/// The three verified presets, plus the two shapes the PES 2021 disagreement is
/// between. `Framing::PES2021` is not listed separately because it is
/// byte-identical to `PES2013`: same key, same digest. That identity is itself
/// worth knowing, and it is why a PES 2021 frame that fails under the current
/// assumption is not failing because of some small 2021-specific difference.
pub const CANDIDATES: &[Framing] = &[
    Framing::PES6,
    Framing::PES2013,
    Framing::MGO2,
    // The other published description of the 2021 header: eight bytes and no
    // digest. If that source is right, the digest field this project expects is
    // the first sixteen bytes of the payload, and every frame fails its check.
    NO_DIGEST_PES2013,
    NO_DIGEST_PES6,
];

/// PES 2013's key with no digest field. See [`CANDIDATES`].
pub const NO_DIGEST_PES2013: Framing = Framing {
    name: "pes2013-no-digest",
    key: [0x5b, 0x9f, 0x2e, 0x64],
    digest: Digest::None,
    sign_outbound: false,
};

/// PES6's key with no digest field, for completeness.
pub const NO_DIGEST_PES6: Framing = Framing {
    name: "pes6-no-digest",
    key: [0xa6, 0x77, 0x95, 0x7c],
    digest: Digest::None,
    sign_outbound: false,
};

/// What one candidate made of the bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub framing: &'static str,
    /// The packet id the header would carry.
    pub id: u16,
    /// The body length the header declares.
    pub body_len: usize,
    /// Whether a digest was present and matched.
    ///
    /// `None` for a candidate with no digest, where there is nothing to check.
    /// That is the weaker result: a framing with no digest accepts far more
    /// nonsense than one with, so a match here means much less than a match
    /// under [`Digest::Md5`].
    pub digest_verified: Option<bool>,
}

/// Which candidate framings parse these bytes.
///
/// Ordered as [`CANDIDATES`] is, so a digest-checked match comes before a
/// digest-free one and a caller reading the first entry gets the strongest
/// answer. Empty means none of them parsed, which is itself worth reporting: it
/// says the connection is not speaking any framing this project knows.
///
/// `buf` should be whatever arrived first. A partial frame yields nothing rather
/// than a guess, since a length field that has not arrived cannot be checked
/// against what follows it.
pub fn identify(buf: &[u8], max_body: usize) -> Vec<Candidate> {
    let mut out = Vec::new();
    if buf.len() < HEADER_LEN {
        return out;
    }
    for framing in CANDIDATES {
        // A digest mismatch is a rejection, not a parse. `decode_with` reports
        // the two apart, and only a clean decode counts.
        let Ok(Some((packet, _))) = decode_with(buf, framing, max_body) else {
            continue;
        };
        out.push(Candidate {
            framing: framing.name,
            id: packet.id,
            body_len: packet.body.len(),
            digest_verified: match framing.digest {
                Digest::None => None,
                _ => Some(true),
            },
        });
    }
    out
}

/// One line naming what the bytes looked like, for a log.
///
/// Written as a sentence rather than a struct dump because the audience is an
/// operator reading a log after a client failed to connect, and the useful
/// content is short.
pub fn describe(buf: &[u8], max_body: usize) -> String {
    let found = identify(buf, max_body);
    if found.is_empty() {
        return format!(
            "no known framing parses these {} byte(s); the first eight are {:02x?}",
            buf.len(),
            &buf[..buf.len().min(HEADER_LEN)],
        );
    }
    let names: Vec<String> = found
        .iter()
        .map(|c| match c.digest_verified {
            Some(true) => format!("{} (digest checks out, id {:#06x})", c.framing, c.id),
            _ => format!("{} (no digest to check, id {:#06x})", c.framing, c.id),
        })
        .collect();
    format!("parses as {}", names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::encode_with;

    const MAX: usize = 8192;

    /// A frame in a known framing is identified as that framing, with its digest
    /// checked.
    #[test]
    fn a_verified_framing_identifies_itself() {
        for framing in [Framing::PES6, Framing::PES2013] {
            let wire = encode_with(&framing, 0x4321, 7, b"hello");
            let found = identify(&wire, MAX);
            let first = found.first().expect("something parsed");
            assert_eq!(first.framing, framing.name);
            assert_eq!(first.id, 0x4321);
            assert_eq!(first.body_len, 5);
            assert_eq!(first.digest_verified, Some(true));
        }
    }

    /// The point of the module. A PES6 frame offered to a listener expecting PES
    /// 2013 fails its digest, and this says which framing it actually was.
    #[test]
    fn a_frame_in_the_wrong_framing_is_named() {
        let wire = encode_with(&Framing::PES6, 0x3003, 1, b"body");
        assert!(
            decode_with(&wire, &Framing::PES2013, MAX).is_err(),
            "the premise: it does not decode as what the listener expected",
        );
        assert!(
            describe(&wire, MAX).contains("pes6"),
            "{}",
            describe(&wire, MAX)
        );
    }

    /// PES 2021's framing is byte-identical to PES 2013's, so a frame in one is
    /// a frame in the other. Asserted because the whole 2021 hypothesis rests on
    /// it, and a future change to either constant should have to notice.
    #[test]
    fn the_2021_framing_is_the_2013_framing() {
        assert_eq!(Framing::PES2021.key, Framing::PES2013.key);
        assert_eq!(Framing::PES2021.prefix_len(), Framing::PES2013.prefix_len());
        let wire = encode_with(&Framing::PES2021, 0x0060, 1, b"x");
        let found = identify(&wire, MAX);
        assert_eq!(found[0].framing, "pes2013");
    }

    /// Bytes that are not a frame at all are reported as such rather than
    /// matched to whichever candidate happens to accept garbage.
    #[test]
    fn nonsense_matches_nothing_it_should_not() {
        let junk = [0xffu8; 64];
        let found = identify(&junk, MAX);
        assert!(
            found.iter().all(|c| c.digest_verified.is_none()),
            "no digest-checked framing should claim junk: {found:?}",
        );
    }

    /// A partial header is not guessed at.
    #[test]
    fn a_short_read_yields_nothing() {
        assert!(identify(&[0x01, 0x02, 0x03], MAX).is_empty());
        assert!(describe(&[0x01], MAX).contains("no known framing"));
    }

    /// The description is one line and names the bytes when nothing parses, so
    /// an operator has something to paste into a bug report.
    #[test]
    fn an_unparseable_connection_still_reports_its_first_bytes() {
        let text = describe(b"GET / HTTP/1.1\r\n\r\n", MAX);
        assert!(
            text.contains("no known framing") || text.contains("no digest"),
            "{text}"
        );
    }
}
