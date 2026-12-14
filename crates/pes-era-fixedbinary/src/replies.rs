//! What the recorded session shows each request with.
//!
//! Recorded per request (observed where probed, inferred otherwise) rather than
//! derived, because derivation does not work here. An earlier version of this project claimed
//! replies sit at request `+1` or `+2`; that is directionally true and useless as
//! a rule, because request and reply ids interleave in the same space. Testing
//! whether `N+1` is a known response id says nothing, since `N+1` is frequently
//! another request.
//!
//! What the recorded replies show instead:
//!
//! - Most requests are answered on `+1` or `+2`, but several send more than one
//!   packet, and when they do the **broadcast to other occupants goes first and
//!   the reply to the requester last**. 0x436f (ready) sends `0x4371` then
//!   `0x4370`; 0x4360 (start match) sends `0x4362` then `0x4361`.
//! - List responses occupy a contiguous begin, entry, end run.
//! - 0x4350 (room settings relay) answers on the request's own id.
//!
//! This table exists for two reasons. It tells the unhandled-packet seam which
//! reply belongs on which request, and it tells whoever implements the next
//! handler what to look for before they probe. See `docs/coverage.md`
//! section 1.
//!
//! # The default answer
//!
//! On the login, network-menu and main services an unknown request is answered
//! on `id + 1` with a four-byte success status (observed). So anything absent
//! from this table is answered that way. The news service ignores unknown
//! packets instead (observed), which is why `pes-service-news` answers nothing.
//!
//! # Rows here are service-scoped in reality
//!
//! 0x3080 is registered on the main service, not the login service, so
//! `0x3080` on a login connection falls through to the default handler and comes
//! back as `0x3081` rather than the `0x3082` its handler sends. This table is the
//! union across services and does not model that. Where a row is marked from a
//! probe, the probe was against the login service.

/// How the recorded session shows one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyShape {
    /// A single reply carrying a signed status code, which is the shape a
    /// refusal fits into. These are the only ones the seam will answer.
    Status(u16),
    /// A begin, entry, end run.
    List { begin: u16, entry: u16, end: u16 },
    /// A begin and an end with no separate entry packet observed.
    Bounded { begin: u16, end: u16 },
    /// Answered, but not in a shape a refusal fits, or in a shape not yet
    /// understood. The seam records these and leaves them unanswered rather than
    /// guessing a body.
    Other,
    /// Not answered at all. The client sends it and moves on.
    ///
    /// A real shape rather than an oversight, and the one case where staying
    /// silent is correct rather than merely safe. Sending a refusal here would
    /// put a packet on the wire the client is not expecting.
    Silent,
}

/// Request id to reply shape, for every request with a recorded answer.
///
/// Sorted by id so a binary search works and so the gaps are visible when
/// reading. The comment on each row names the request.
pub const REPLIES: &[(u16, ReplyShape)] = &[
    // --- news and server list service, port 10881 ---
    // 0x2005 (server list)
    (
        0x2005,
        ReplyShape::List {
            begin: 0x2002,
            entry: 0x2003,
            end: 0x2004,
        },
    ),
    // 0x2006 (time)
    (0x2006, ReplyShape::Status(0x2007)),
    // 0x2008 (news)
    (
        0x2008,
        ReplyShape::List {
            begin: 0x2009,
            entry: 0x200a,
            end: 0x200b,
        },
    ),
    // 0x2200 (web server list)
    (
        0x2200,
        ReplyShape::List {
            begin: 0x2201,
            entry: 0x2202,
            end: 0x2203,
        },
    ),
    // --- login and profile service ---
    // 0x3001. Answers 0x3002 with sixteen zero bytes.
    (0x3001, ReplyShape::Other),
    // 0x3003 (login)
    (0x3003, ReplyShape::Status(0x3004)),
    // 0x3010 (profile list). One packet, not a run, despite being a list of profiles:
    // the count is fixed at three so it fits in a single fixed-length body.
    (0x3010, ReplyShape::Other),
    // 0x3020 (create profile)
    (0x3020, ReplyShape::Status(0x3022)),
    // 0x3030 (delete profile)
    (0x3030, ReplyShape::Status(0x3032)),
    // 0x3040 (select profile). Status first, then the selected-profile body on 0x3042.
    (0x3040, ReplyShape::Status(0x3041)),
    // 0x3050. Probed: 0x3052 with a 71-byte body, so data rather than a status.
    (0x3050, ReplyShape::Other),
    // 0x3060. Probed: 0x3062 with a single byte, so not a four-byte status.
    (0x3060, ReplyShape::Other),
    // 0x3070 (match history)
    (
        0x3070,
        ReplyShape::Bounded {
            begin: 0x3071,
            end: 0x3073,
        },
    ),
    // 0x3080. Its handler sends 0x3082 then 0x3086, but it is registered on the
    // main service; on a login connection this falls through to the default
    // handler and comes back as 0x3081. Recorded as the handler's shape.
    (0x3080, ReplyShape::Other),
    // 0x3087. Match exit accounting. Sends nothing; also arrives on
    // 'exit match series'.
    (0x3087, ReplyShape::Silent),
    // 0x3088. Uploads a settings blob, zlib-compressed, into one of two
    // per-profile slots chosen by byte 2 of the body. Sends nothing.
    (0x3088, ReplyShape::Silent),
    // 0x3089
    (0x3089, ReplyShape::Status(0x308b)),
    // 0x308a (settings download). Its handler pushes 0x3087, 0x3088 and 0x3089, but
    // probing a freshly authenticated session got nothing back at all: it sends
    // stored settings and there were none. State-dependent, so treated as silent
    // rather than answered with a shape that may not apply.
    (0x308a, ReplyShape::Silent),
    // 0x3090
    (0x3090, ReplyShape::Status(0x3091)),
    // 0x3100
    (0x3100, ReplyShape::Status(0x3101)),
    // 0x3120. Probed: 0x3121 with four bytes then 0x3123 with none, so a
    // bounded list rather than the unknown shape this was first recorded as.
    (
        0x3120,
        ReplyShape::Bounded {
            begin: 0x3121,
            end: 0x3123,
        },
    ),
    // 0x308c, leave lobby. The default answer, 0x308d with four zero bytes, is
    // what it gets (observed). Left out of this table on purpose, so the seam
    // produces exactly that.

    // --- lobby and player info ---
    // 0x4100. Sends 0x4101 then 0x4103.
    (0x4100, ReplyShape::Other),
    // 0x4102 (profile detail)
    (0x4102, ReplyShape::Status(0x4103)),
    // 0x4110 (comment), the PES6 meaning. PES5 uses this id for
    // setfavouriteTeam and answers on 0x4112 instead.
    (0x4110, ReplyShape::Status(0x4111)),
    // 0x4114 (favourite player), PES5-era
    (0x4114, ReplyShape::Status(0x4116)),
    // 0x4200 (lobby list). One packet carrying the whole list.
    (0x4200, ReplyShape::Other),
    // 0x4202 (enter lobby). Status, then 0x4220 to the lobby.
    (0x4202, ReplyShape::Status(0x4203)),
    // 0x4210 (user list)
    (
        0x4210,
        ReplyShape::List {
            begin: 0x4211,
            entry: 0x4212,
            end: 0x4213,
        },
    ),
    // --- rooms ---
    // 0x4300 (room list)
    (
        0x4300,
        ReplyShape::List {
            begin: 0x4301,
            entry: 0x4302,
            end: 0x4303,
        },
    ),
    // 0x4310 (create room)
    (0x4310, ReplyShape::Status(0x4311)),
    // 0x4320 (join room). Status, then the peer address run.
    (0x4320, ReplyShape::Status(0x4321)),
    // 0x4323 (challenge answer), PES5-era
    (0x4323, ReplyShape::Other),
    // 0x4325 (cancel challenge), PES5-era
    (0x4325, ReplyShape::Other),
    // 0x432a (room exit)
    (0x432a, ReplyShape::Status(0x432b)),
    // 0x4345 (peer addresses)
    (
        0x4345,
        ReplyShape::List {
            begin: 0x4346,
            entry: 0x4347,
            end: 0x4348,
        },
    ),
    // 0x4349 (set owner)
    (0x4349, ReplyShape::Status(0x434a)),
    // 0x434d (rename room)
    (0x434d, ReplyShape::Status(0x434e)),
    // 0x4350 (room settings relay). Answers on the request's own id, which is the one
    // place in this table the reply is not numerically after the request.
    (0x4350, ReplyShape::Status(0x4350)),
    // 0x4351. Sends 0x4351 then 0x4352.
    (0x4351, ReplyShape::Other),
    // --- match ---
    // 0x4360 (start match). Broadcasts 0x4362, then replies 0x4361.
    (0x4360, ReplyShape::Status(0x4361)),
    // 0x4363 (participate). Broadcasts 0x4365, then replies 0x4364.
    (0x4363, ReplyShape::Status(0x4364)),
    // 0x4364 (match time), PES5-era
    (0x4364, ReplyShape::Other),
    // 0x4366 (spectate), the PES6 meaning. PES5 uses this id for selectTeam
    // and answers on the same 0x4367.
    (0x4366, ReplyShape::Status(0x4367)),
    // 0x4368 (goal), PES5-era
    (0x4368, ReplyShape::Status(0x4369)),
    // 0x4369 (sides). Replies 0x436a to the sender, then broadcasts
    // 0x436b to the room (observed in the captured PES6 session).
    (0x4369, ReplyShape::Status(0x436a)),
    // 0x436c (game settings). Replies 0x436d to the sender, then broadcasts
    // 0x436e to the room (inferred, docs/pes5-pes6-reference-facts.md,
    // section 7).
    (0x436c, ReplyShape::Status(0x436d)),
    // 0x436f (ready). Broadcasts 0x4371, then replies 0x4370.
    (0x436f, ReplyShape::Status(0x4370)),
    // 0x4370 (match exit), PES5-era
    (0x4370, ReplyShape::Status(0x4371)),
    // 0x4373 (team selected)
    (0x4373, ReplyShape::Status(0x4374)),
    // 0x4375 (goal)
    (0x4375, ReplyShape::Status(0x4376)),
    // 0x4377 (match state)
    (0x4377, ReplyShape::Status(0x4378)),
    // 0x4380 (forced cancel). Broadcasts 0x4365, then replies 0x4381.
    (0x4380, ReplyShape::Status(0x4381)),
    // 0x4383 (back to match menu)
    (0x4383, ReplyShape::Status(0x4384)),
    // 0x4385 (match clock)
    (0x4385, ReplyShape::Status(0x4386)),
    // --- chat, social, search ---
    // 0x4400 (chat)
    (0x4400, ReplyShape::Status(0x4402)),
    // Friends and blocking: the default answer is request + 1 (observed); the
    // inferred answers agree on five of the six, the exception being 0x4510 at
    // + 2.
    (0x4504, ReplyShape::Status(0x4505)),
    (0x4508, ReplyShape::Status(0x4509)),
    (0x450b, ReplyShape::Status(0x450c)),
    (0x4510, ReplyShape::Status(0x4512)),
    (0x4520, ReplyShape::Status(0x4521)),
    (0x4522, ReplyShape::Status(0x4523)),
    // 0x4580 (friend list)
    (
        0x4580,
        ReplyShape::Bounded {
            begin: 0x4581,
            end: 0x4583,
        },
    ),
    // 0x4600 (player search)
    (
        0x4600,
        ReplyShape::Bounded {
            begin: 0x4601,
            end: 0x4603,
        },
    ),
    // 0x4780 (inbox)
    (
        0x4780,
        ReplyShape::Bounded {
            begin: 0x4781,
            end: 0x4783,
        },
    ),
    // 0x4a00 (quick match search), PES5-era
    (0x4a00, ReplyShape::Status(0x4a01)),
    // 0x4b00 (ping)
    (0x4b00, ReplyShape::Status(0x4b01)),
    // Groups. The default answer is request + 1 (observed), and the inferred
    // answers agree on all twenty-two. Recorded in
    // `corpus/seam/captured-fb-groups.json`.
    (
        0x5020,
        ReplyShape::Bounded {
            begin: 0x5021,
            end: 0x5023,
        },
    ),
    (0x5024, ReplyShape::Status(0x5025)),
    (0x5030, ReplyShape::Status(0x5031)),
    (0x5032, ReplyShape::Status(0x5033)),
    (0x5036, ReplyShape::Status(0x5037)),
    (
        0x503a,
        ReplyShape::Bounded {
            begin: 0x503b,
            end: 0x503d,
        },
    ),
    (0x5040, ReplyShape::Status(0x5041)),
    (0x5043, ReplyShape::Status(0x5044)),
    (0x5047, ReplyShape::Status(0x5048)),
    (0x5050, ReplyShape::Status(0x5051)),
    (
        0x5060,
        ReplyShape::Bounded {
            begin: 0x5061,
            end: 0x5063,
        },
    ),
    (
        0x5070,
        ReplyShape::Bounded {
            begin: 0x5071,
            end: 0x5073,
        },
    ),
    (0x5084, ReplyShape::Status(0x5085)),
    (0x5087, ReplyShape::Status(0x5088)),
    (0x5089, ReplyShape::Status(0x508a)),
    (0x508b, ReplyShape::Status(0x508c)),
    (
        0x508e,
        ReplyShape::Bounded {
            begin: 0x508f,
            end: 0x5091,
        },
    ),
    (0x50a0, ReplyShape::Status(0x50a1)),
    (0x50a3, ReplyShape::Status(0x50a4)),
    (0x50a7, ReplyShape::Status(0x50a8)),
    (0x50b0, ReplyShape::Status(0x50b1)),
    (0x50c0, ReplyShape::Status(0x50c1)),
    (0x50d0, ReplyShape::Status(0x50d1)),
    (0x50e0, ReplyShape::Status(0x50e1)),
    (0x50f0, ReplyShape::Status(0x50f1)),
    (0x50f2, ReplyShape::Status(0x50f3)),
    // 0x6020 (quick game search)
    (0x6020, ReplyShape::Status(0x6021)),
    // Inferred: 0x6023 is answered with 0x6024 and 0x6030 with 0x6031, the
    // only known description of how the search ends.
    (0x6023, ReplyShape::Status(0x6024)),
    (0x6030, ReplyShape::Status(0x6031)),
];

/// The reply shape for a request, if the recorded session handles it.
pub fn shape_for(request: u16) -> Option<ReplyShape> {
    REPLIES
        .binary_search_by_key(&request, |(id, _)| *id)
        .ok()
        .map(|i| REPLIES[i].1)
}

/// The packet a status-shaped reply for this request belongs on.
///
/// `None` where the recorded session shows in a shape a status code does not fit. The
/// seam handles those separately rather than sending a body of the wrong shape.
pub fn status_reply_for(request: u16) -> Option<u16> {
    match shape_for(request) {
        Some(ReplyShape::Status(id)) => Some(id),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted_and_unique() {
        // binary_search_by_key depends on this, and a hand-maintained table is
        // exactly the kind that drifts out of order during an edit.
        for pair in REPLIES.windows(2) {
            assert!(
                pair[0].0 < pair[1].0,
                "table out of order at {:#06x} then {:#06x}",
                pair[0].0,
                pair[1].0
            );
        }
    }

    #[test]
    fn lookup_finds_known_requests() {
        assert_eq!(status_reply_for(0x4310), Some(0x4311));
        assert_eq!(status_reply_for(0x436f), Some(0x4370));
        assert_eq!(status_reply_for(0x4385), Some(0x4386));
    }

    #[test]
    fn list_requests_have_no_status_reply() {
        // A refusal must not be sent on a list begin: the client is waiting for a
        // run, and a 4-byte status body in its place is a different shape.
        assert_eq!(status_reply_for(0x4300), None);
        assert_eq!(status_reply_for(0x4345), None);
        assert_eq!(status_reply_for(0x4210), None);
        assert!(matches!(shape_for(0x4300), Some(ReplyShape::List { .. })));
    }

    #[test]
    fn a_silent_request_is_not_refused() {
        // The client sends these and moves on. A refusal would put a packet on
        // the wire it is not expecting, which is worse than the silence the seam
        // would otherwise be criticised for.
        assert_eq!(shape_for(0x3087), Some(ReplyShape::Silent));
        assert_eq!(shape_for(0x3088), Some(ReplyShape::Silent));
        assert_eq!(status_reply_for(0x3087), None);
        assert_eq!(status_reply_for(0x3088), None);
    }

    #[test]
    fn unknown_requests_have_no_shape() {
        // `0x5030` used to stand here as an unhandled group packet. It has a
        // handler now, so
        // the example has to be a request nobody implements: `0x7777` is one
        // the seam was probed with.
        assert_eq!(shape_for(0x7777), None);
        assert_eq!(status_reply_for(0x7777), None);
    }

    #[test]
    fn every_group_request_has_a_shape() {
        // Twenty-six, inferred. A row lost in an edit would send its request
        // back to the unhandled-packet seam without anything else failing.
        for id in [
            0x5020u16, 0x5024, 0x5030, 0x5032, 0x5036, 0x503a, 0x5040, 0x5043, 0x5047, 0x5050,
            0x5060, 0x5070, 0x5084, 0x5087, 0x5089, 0x508b, 0x508e, 0x50a0, 0x50a7, 0x50a3, 0x50b0,
            0x50c0, 0x50d0, 0x50e0, 0x50f0, 0x50f2,
        ] {
            assert!(shape_for(id).is_some(), "{id:#06x}");
        }
    }

    #[test]
    fn relay_room_settings_answers_on_its_own_id() {
        // The one row where the reply is not numerically after the request. Worth
        // a test because it is the row an "always +1" refactor would silently break.
        assert_eq!(status_reply_for(0x4350), Some(0x4350));
    }

    #[test]
    fn table_agrees_with_the_handlers_we_already_implement() {
        // These were derived from captures independently of this table, so
        // agreement is a real cross-check rather than a tautology.
        use pes_world::command::Operation;
        for (op, expected) in [
            (Operation::CreateRoom, 0x4311),
            (Operation::SetReady, 0x4370),
            (Operation::StartMatch, 0x4361),
            (Operation::SelectTeam, 0x4374),
            (Operation::ReportMatchState, 0x4378),
            (Operation::ReportGoal, 0x4376),
            (Operation::ReportClock, 0x4386),
        ] {
            assert_eq!(
                crate::reply_packet_for(op),
                Some(expected),
                "{op:?} disagrees with the recorded session table",
            );
        }
    }
}
