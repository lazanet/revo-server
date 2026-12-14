//! The login service's fixed-response handlers.
//!
//! A large share of this service is packets the recorded session shows with a
//! constant. They carry no domain state, so they never reach the World; they are
//! answered from [`crate::Pes6Profile::handle_directly`] the way heartbeats are.
//!
//! Every constant here was probed against the recorded session and then checked
//! against its handler source. Both were needed: three of these disagreed with a
//! first reading, and one disagreed with a first probe.
//!
//! # What "unknown" means in this file
//!
//! Several are named `UNKNOWN_*`, meaning nobody has documented what the client
//! does with them. They are
//! supported in the sense that the client proceeds, and unexplained in the sense
//! that nobody knows why. Recording that honestly is better than inventing a name
//! that implies understanding.

/// Reply to `0x3001`, the session hello. Sixteen zero bytes.
pub const HELLO_REPLY_LEN: usize = 16;

/// Reply to `0x3050`. Seventy-one zero bytes, `0x47` in the recorded session.
pub const UNKNOWN_3050_REPLY_LEN: usize = 0x47;

/// PES6's `0x3052` body length (READ, parser `0xb76cb0`): u32 status (any
/// non-zero aborts), u8, u32, u8, four u32, a 19-character date at 26, five
/// u32, u16, four u16.
pub const PES6_3052_LEN: usize = 75;
/// Where the date sits in PES6's `0x3052` (READ, `0xb76cb0`).
pub const PES6_3052_DATE_AT: usize = 26;

/// PES6's `0x3052`: zeros, and the server's time (UTC) as
/// `YYYY-MM-DD HH:MM:SS` where the client reads a date (chosen: what the
/// date means to the client is not read). PES5's parser (`0x83dd00`) reads
/// 46 bytes and no date, and keeps the 71 zero bytes.
pub fn dated_3052_body(now: i64) -> Vec<u8> {
    let mut body = vec![0u8; PES6_3052_LEN];
    let date = pes_world::clock::date_time(now);
    body[PES6_3052_DATE_AT..PES6_3052_DATE_AT + 19].copy_from_slice(&date.as_bytes()[..19]);
    body
}

/// Reply to `0x3060`. A single zero byte.
///
/// Not four (observed). Fourteen and four bytes are the other lengths seen;
/// the single byte is what the recorded session carries.
pub const UNKNOWN_3060_REPLY_LEN: usize = 1;

/// Settings are not available for this profile.
///
/// Sent on `0x3087` in answer to `0x308a` whenever the server is not storing
/// settings, which is the default. Observed live as `ff ff fe dd`.
pub const SETTINGS_UNAVAILABLE: u32 = 0xffff_fedd;

/// Four zero bytes, the success status this service uses throughout.
pub const OK: [u8; 4] = [0, 0, 0, 0];

/// Sent on `0x3004` (`LOGIN_AUTH_REPLY`) in place of [`OK`] when the
/// credential is refused: a banned account, or an unrecognised one under
/// `AuthMode::Registered`. See `pes_identity::AuthMode`.
///
/// **Inferred**, for both dialects: a credential with no account is answered
/// with `0xffff_ff10`, an account already online with `0xffff_ff11` and a
/// roster-hash mismatch with `0xffff_ff12`, neither of which this service
/// checks. No capture shows a recorded session refusing this packet, so how a
/// client presents the code is not established.
pub const LOGIN_REFUSED: [u8; 4] = [0xff, 0xff, 0xff, 0x10];

/// A reply this service sends without consulting any state.
pub struct FixedReply {
    pub packets: &'static [(u16, Fixed)],
}

/// The body of one fixed reply.
pub enum Fixed {
    /// N zero bytes.
    Zeros(usize),
    /// A four-byte big-endian value.
    Word(u32),
}

impl Fixed {
    pub fn render(&self, out: &mut Vec<u8>) {
        match self {
            Fixed::Zeros(n) => out.extend(std::iter::repeat_n(0u8, *n)),
            Fixed::Word(w) => out.extend_from_slice(&w.to_be_bytes()),
        }
    }
}

/// Request to reply, for everything on this service that is a constant.
///
/// Sorted by request id. Each row names the request.
pub const FIXED: &[(u16, &[(u16, Fixed)])] = &[
    // 0x3001. Session hello.
    (0x3001, &[(0x3002, Fixed::Zeros(HELLO_REPLY_LEN))]),
    // 0x3050
    (0x3050, &[(0x3052, Fixed::Zeros(UNKNOWN_3050_REPLY_LEN))]),
    // 0x3060
    (0x3060, &[(0x3062, Fixed::Zeros(UNKNOWN_3060_REPLY_LEN))]),
    // 0x3070 (match history) used to be here, answering an empty run
    // unconditionally, which is the recorded session's choice and not evidence
    // the field does not exist. It has moved to the
    // World, on the same `0x3072` layout PES5's unmodified handler uses; see
    // `crate::Pes6Profile` and `crate::pes5::match_results_body`.
    // 0x3080. Two packets, and the second is empty rather than a status. An
    // empty body is a legitimate reply in this protocol and not an omission.
    (
        0x3080,
        &[(0x3082, Fixed::Zeros(4)), (0x3086, Fixed::Zeros(0))],
    ),
    // 0x3087. **PES6 answers nothing at all** (observed), and this table
    // follows PES6. An empty run of packets is
    // how that is spelled: the request is answered by being consumed, which is
    // not the same as falling through to the unhandled seam and being refused.
    //
    // PES5's version is a real match-result recording path. It is not lost, it
    // belongs to `crate::profile_pes5`, and this row is why a PES6 connection
    // does not accidentally run it.
    (0x3087, &[]),
    // 0x3089. Also stores settings as a side effect, which this does not yet do.
    (0x3089, &[(0x308b, Fixed::Zeros(4))]),
    // `0x308a` used to be here, answering "no settings stored" unconditionally,
    // which is what the recorded session does with settings storage switched off. It
    // has moved to the World now that there is somewhere to keep them: a profile
    // with both blobs uploaded gets them back, and one without still gets
    // `SETTINGS_UNAVAILABLE`. The constant stays; see `crate::Pes6Profile`.
    // 0x3090
    (0x3090, &[(0x3091, Fixed::Zeros(4))]),
    // 0x3100
    (0x3100, &[(0x3101, Fixed::Zeros(4))]),
    // 0x3120. PES6's answer is PES5's.
    (
        0x3120,
        &[(0x3121, Fixed::Zeros(4)), (0x3123, Fixed::Zeros(0))],
    ),
];

/// The fixed reply for a request, if there is one.
pub fn fixed_reply(request: u16) -> Option<&'static [(u16, Fixed)]> {
    FIXED
        .binary_search_by_key(&request, |(id, _)| *id)
        .ok()
        .map(|i| FIXED[i].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty reply run is a real answer. It says "consumed, nothing to send",
    /// which is what PES6 does with `0x3087`, and it must not be confused with
    /// the request having no entry at all.
    #[test]
    fn a_consumed_request_is_told_apart_from_an_unknown_one() {
        assert_eq!(
            fixed_reply(0x3087).map(<[_]>::len),
            Some(0),
            "answered with nothing"
        );
        assert!(fixed_reply(0x9999).is_none(), "no entry at all");
    }

    #[test]
    fn the_pes6_3052_carries_the_date_at_26() {
        let body = dated_3052_body(1_791_158_401);
        assert_eq!(body.len(), 75);
        assert_eq!(&body[..4], &[0; 4], "a zero status");
        assert_eq!(&body[26..45], b"2026-10-05 00:00:01");
        assert!(body[45..].iter().all(|b| *b == 0));
    }

    #[test]
    fn the_3080_reply_is_a_status_and_an_empty_packet() {
        let reply = fixed_reply(0x3080).unwrap();
        assert_eq!(
            reply.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [0x3082, 0x3086]
        );
        let mut body = Vec::new();
        reply[1].1.render(&mut body);
        assert!(body.is_empty(), "the second packet is empty, not a status");
    }

    #[test]
    fn the_table_is_sorted_for_binary_search() {
        for pair in FIXED.windows(2) {
            assert!(pair[0].0 < pair[1].0, "out of order at {:#06x}", pair[0].0);
        }
    }

    #[test]
    fn the_hello_reply_is_sixteen_zeros_not_four() {
        // Every other status on this service is four bytes, so sixteen is the
        // kind of value that gets "corrected" by someone tidying up.
        let reply = fixed_reply(0x3001).unwrap();
        assert_eq!(reply.len(), 1);
        assert_eq!(reply[0].0, 0x3002);
        let mut body = Vec::new();
        reply[0].1.render(&mut body);
        assert_eq!(body, vec![0u8; 16]);
    }

    #[test]
    fn the_3060_reply_is_a_single_byte() {
        // Fourteen and four bytes are the other lengths seen; the captured
        // server sends one.
        let mut body = Vec::new();
        fixed_reply(0x3060).unwrap()[0].1.render(&mut body);
        assert_eq!(body, vec![0u8]);
    }

    /// The word itself, which the profile still sends for a client that has
    /// uploaded nothing. Observed live.
    #[test]
    fn settings_unavailable_is_the_observed_word() {
        assert_eq!(SETTINGS_UNAVAILABLE.to_be_bytes(), [0xff, 0xff, 0xfe, 0xdd]);
    }

    /// Answering it from the table would mean the World never saw the request,
    /// so a profile with settings stored could never get them back.
    #[test]
    fn asking_for_settings_is_not_a_fixed_reply() {
        assert!(fixed_reply(0x308a).is_none());
    }

    /// Answering it from the table would mean the World never saw the
    /// request, so a profile with recorded matches could never get its
    /// history back.
    #[test]
    fn match_results_are_not_a_fixed_reply() {
        assert!(fixed_reply(0x3070).is_none());
    }

    #[test]
    fn the_3120_end_marker_is_empty() {
        let reply = fixed_reply(0x3120).unwrap();
        let mut end = Vec::new();
        reply[1].1.render(&mut end);
        assert!(end.is_empty(), "0x3123 carries no body");
    }

    #[test]
    fn a_request_with_no_fixed_reply_is_not_in_the_table() {
        // These do real work and must not be short-circuited by this table.
        for id in [0x3003u16, 0x3010, 0x3020, 0x3030, 0x3040] {
            assert!(fixed_reply(id).is_none(), "{id:#06x} is not a constant");
        }
    }
}
