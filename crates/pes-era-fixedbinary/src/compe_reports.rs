//! The `0x81xx` reports a PES5 or PES6 client sends while it plays a match
//! that belongs to a competition: the match-end result, the in-match events,
//! one summary line, and (PES6) the request that enters the match.
//!
//! READ from both clients (`docs/pes6-competition.md`, "The in-match
//! reports"). Every reply the client routes (`0x8141`, `0x8143`, `0x814b`,
//! `0x8151`-`0x8159`) is parsed as one big-endian u32 status and nothing else
//! (PES6 parsers `0xb72ca0`, `0xb72d90`, `0xb72d40`, `0xb72f70`, `0xb73020`,
//! `0xb73110`, `0xb731c0`, `0xb73270`; PES5 routes the same ids through
//! `0x843950`). So the client expects no content from the server for any of
//! them: the schedule, standings and playoff notices a competition shows come
//! from the `0x9xxx` requests and the ranking page, not from this family.
//!
//! What the status does is READ for the two requests with their own wait loop:
//!
//! - `0x8140` (PES6 script step at `0xa5c1e0`, wait slot `0x9b`): status 0
//!   and any other status both end the step, the match flow then moves on to
//!   its state `0xe` (`0xa5a2cb`). A reply that never comes ends the step
//!   after 7200 frames.
//! - `0x814a` (PES6 script step at `0xa5b520`, wait slot `0x9d`): status 0
//!   returns 4 when the competition is not yet over (`0xa5c470`), which the
//!   caller (`0xa80346`) turns into the match setup states 9 to 12; status 0
//!   once the competition is over, and every other status, return 3, which
//!   sends the client to its leave states (`0xa805d1`, state `0x15`).
//!
//! The in-match events are counted by the client itself in six per-slot byte
//! tables (`0x3bebde8`, `0x3bebe10`, `0x3bebe38`, `0x3bebe60`, `0x3bebe88`,
//! `0x3bebeb0`, 40 slots each, cleared at match start in state `0xa`,
//! `0xa5a12f`), one table of the pair for the local side and one for the
//! other, and each event is also sent here.

use pes_proto::Packet;
use pes_runtime::PacketBuf;

/// `0x8140`, PES5 and PES6: the end-of-match result.
pub const RESULT: u16 = 0x8140;
/// `0x8142`, PES5 only: the same record with a byte before and after.
pub const RESULT_FRAMED: u16 = 0x8142;
/// `0x814a`, PES6 only: enter the competition's match (empty body).
pub const ENTER_MATCH: u16 = 0x814a;
/// `0x8150`: a goal.
pub const GOAL: u16 = 0x8150;
/// `0x8152`: an assist.
pub const ASSIST: u16 = 0x8152;
/// `0x8154`: a summary line of 28 bytes and two u16.
pub const SUMMARY: u16 = 0x8154;
/// `0x8156`: a booking of the lighter kind.
pub const BOOKING: u16 = 0x8156;
/// `0x8158`: a booking of the heavier kind.
pub const SENDING_OFF: u16 = 0x8158;

/// Status 0 is the only success the client's wait loops distinguish.
const OK: [u8; 4] = 0i32.to_be_bytes();
/// A body that does not have the layout the client's own sender writes.
/// CHOSEN: nothing in the client reads a negative status here beyond "not 0".
const MALFORMED: [u8; 4] = (-1i32).to_be_bytes();

/// The "no scorer" and "no assistant" slot (READ: the goal sender writes the
/// low byte of its argument, which is `0xffff` for an own goal, `0xffffffff`
/// while the match phase byte at `0x3beaf90` is 4, and otherwise byte `+0x11`
/// of the scorer's record, `0xa6e3e0`, `0xa63bd0`). The value does not say
/// which of these it was.
pub const NO_SLOT: u8 = 0xff;

/// A parsed request. Fields are in wire order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    /// Two u32 rating-point values the client computed for the two sides
    /// (each is a float clamped to 0.0..=40.0 by `0xa5c0e0` and `0xa5c160`,
    /// from the final score through `0xa5aa40`), and a u16 read from
    /// `0x3be92b0`, the slot of the asker's registered team in the table at
    /// `0x3be92b2` (INFERRED from the table walk in `0xa5bcc0`).
    Result {
        own_points: u32,
        team_slot: u16,
        other_points: u32,
    },
    /// PES5 only: the same three values between a leading and a trailing
    /// byte. The callers (`0x496aef`, `0x496c05`, `0x497bff`, `0x497db2`,
    /// `0x497ecc`) pass the trailing byte as 1 or as a caller argument; what
    /// either byte means is not read.
    ResultFramed {
        first: u8,
        own_points: u32,
        team_slot: u16,
        other_points: u32,
        last: u8,
    },
    /// Enter the match.
    Enter,
    /// A goal by squad slot `scorer` (`NO_SLOT` when the client names none,
    /// which includes an own goal). Read from the match event handler
    /// `0xa6e3e0`, which passes the scorer's squad index, byte `+0x11` of the
    /// player record.
    Goal { scorer: u8 },
    /// An assist by squad slot `assistant` (`0xa6e509`).
    Assist { assistant: u8 },
    /// `0x8154`: a byte, 28 bytes copied from the front of a 0x348-byte
    /// record at `0x3bcf630 + (a * 32 + b) * 0x348` (the pair of bytes at
    /// `0x3bdc7e2`, `0x3bdc7e3`; `0xa6e5b0`), and two u16. The sender writes
    /// 7 as the first u16 in the PES6 build (`0xa64113`); the second is the
    /// result of `0x47e050` over the record. INFERRED to be the match-end
    /// summary of the pair, sent after the bookings.
    Summary {
        slot: u8,
        record: [u8; 28],
        first: u16,
        second: u16,
    },
    /// A booking of the lighter kind: the client adds 1 to a per-slot count
    /// (`0xa646ad`, `0xa646be`, tables `0x3bebeb0` and `0x3bebe38`); the card event kind byte is 3 (`0xa6e580`).
    Booking { slot: u8 },
    /// A booking of the heavier kind: the same counts, plus 10 (`0xa6474d`); card event kind byte 4 (`0xa6e56d`).
    SendingOff { slot: u8 },
}

fn be_u16(body: &[u8], at: usize) -> Option<u16> {
    body.get(at..at + 2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
}

fn be_u32(body: &[u8], at: usize) -> Option<u32> {
    body.get(at..at + 4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Parse one request. `None` for an id outside this family or a body of the
/// wrong length: the client's senders write fixed layouts, so a longer or
/// shorter body is not from one.
pub fn parse(id: u16, body: &[u8]) -> Option<Report> {
    let exact = |len: usize| (body.len() == len).then_some(());
    Some(match id {
        RESULT => {
            exact(10)?;
            Report::Result {
                own_points: be_u32(body, 0)?,
                team_slot: be_u16(body, 4)?,
                other_points: be_u32(body, 6)?,
            }
        }
        RESULT_FRAMED => {
            exact(12)?;
            Report::ResultFramed {
                first: body[0],
                own_points: be_u32(body, 1)?,
                team_slot: be_u16(body, 5)?,
                other_points: be_u32(body, 7)?,
                last: body[11],
            }
        }
        ENTER_MATCH => {
            exact(0)?;
            Report::Enter
        }
        GOAL => {
            exact(1)?;
            Report::Goal { scorer: body[0] }
        }
        ASSIST => {
            exact(1)?;
            Report::Assist { assistant: body[0] }
        }
        SUMMARY => {
            exact(33)?;
            let mut record = [0u8; 28];
            record.copy_from_slice(&body[1..29]);
            Report::Summary {
                slot: body[0],
                record,
                first: be_u16(body, 29)?,
                second: be_u16(body, 31)?,
            }
        }
        BOOKING => {
            exact(1)?;
            Report::Booking { slot: body[0] }
        }
        SENDING_OFF => {
            exact(1)?;
            Report::SendingOff { slot: body[0] }
        }
        _ => return None,
    })
}

/// The World's view of a report, for the reports it tallies. The enter
/// request and the PES5-only framed result are answered but not tallied.
fn world_report(report: Report) -> Option<pes_world::competition_reports::Report> {
    use pes_world::competition_reports::Report as W;
    Some(match report {
        Report::Result {
            own_points,
            team_slot,
            other_points,
        } => W::Result {
            own_points,
            team_slot,
            other_points,
        },
        Report::Goal { scorer } => W::Goal { scorer },
        Report::Assist { assistant } => W::Assist { slot: assistant },
        Report::Booking { slot } => W::Booking { slot },
        Report::SendingOff { slot } => W::SendingOff { slot },
        Report::Summary {
            slot,
            record,
            first,
            second,
        } => W::Summary {
            slot,
            record: record.to_vec(),
            first,
            second,
        },
        Report::Enter | Report::ResultFramed { .. } => return None,
    })
}

/// The command that hands a well-formed report to the World, which decides
/// whether it came from a player of a match in play and whether to trust it.
pub fn command(conn: pes_world::ids::ConnId, packet: &Packet) -> Option<pes_world::Command> {
    let report = world_report(parse(packet.id, &packet.body)?)?;
    Some(pes_world::Command::CompetitionReport { conn, report })
}

/// Whether `id` belongs to this family.
pub fn owns(id: u16) -> bool {
    matches!(
        id,
        RESULT | RESULT_FRAMED | ENTER_MATCH | GOAL | ASSIST | SUMMARY | BOOKING | SENDING_OFF
    )
}

/// Answer a request of this family with `id + 1` and a status: 0 for a body
/// with the layout the client writes, -1 for any other.
///
/// The reply never depends on whether the World trusts the report: the
/// client reads only the status, and a refusal here would change what an
/// honest client does (READ for `0x814a`). Trust is the World's decision,
/// made from [`command`]'s output (`pes_world::competition_reports`).
pub fn handle(packet: &Packet, out: &mut PacketBuf) -> bool {
    if !owns(packet.id) {
        return false;
    }
    let status = if parse(packet.id, &packet.body).is_some() {
        OK
    } else {
        MALFORMED
    };
    out.push(packet.id + 1, &status);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_is_two_u32_around_a_u16() {
        let mut body = Vec::new();
        body.extend_from_slice(&24u32.to_be_bytes());
        body.extend_from_slice(&3u16.to_be_bytes());
        body.extend_from_slice(&16u32.to_be_bytes());
        assert_eq!(
            parse(RESULT, &body),
            Some(Report::Result {
                own_points: 24,
                team_slot: 3,
                other_points: 16
            })
        );
        assert_eq!(parse(RESULT, &body[..9]), None);
    }

    #[test]
    fn pes5_result_has_a_byte_each_side() {
        let mut body = vec![2];
        body.extend_from_slice(&40u32.to_be_bytes());
        body.extend_from_slice(&1u16.to_be_bytes());
        body.extend_from_slice(&0u32.to_be_bytes());
        body.push(1);
        assert_eq!(
            parse(RESULT_FRAMED, &body),
            Some(Report::ResultFramed {
                first: 2,
                own_points: 40,
                team_slot: 1,
                other_points: 0,
                last: 1
            })
        );
    }

    #[test]
    fn events_are_one_slot_byte() {
        assert_eq!(parse(GOAL, &[7]), Some(Report::Goal { scorer: 7 }));
        assert_eq!(
            parse(GOAL, &[NO_SLOT]),
            Some(Report::Goal { scorer: NO_SLOT })
        );
        assert_eq!(parse(ASSIST, &[9]), Some(Report::Assist { assistant: 9 }));
        assert_eq!(parse(BOOKING, &[2]), Some(Report::Booking { slot: 2 }));
        assert_eq!(
            parse(SENDING_OFF, &[2]),
            Some(Report::SendingOff { slot: 2 })
        );
        assert_eq!(parse(GOAL, &[]), None);
        assert_eq!(parse(GOAL, &[1, 2]), None);
    }

    #[test]
    fn summary_is_33_bytes() {
        let mut body = vec![4];
        body.extend((0..28).map(|i| i as u8));
        body.extend_from_slice(&7u16.to_be_bytes());
        body.extend_from_slice(&90u16.to_be_bytes());
        let Some(Report::Summary {
            slot,
            record,
            first,
            second,
        }) = parse(SUMMARY, &body)
        else {
            panic!("33 bytes parse");
        };
        assert_eq!((slot, first, second), (4, 7, 90));
        assert_eq!(record[27], 27);
        assert_eq!(parse(SUMMARY, &body[..32]), None);
    }

    #[test]
    fn well_formed_reports_become_world_commands() {
        use pes_world::competition_reports::Report as W;
        let conn = pes_world::ids::ConnId(7);
        assert_eq!(
            command(conn, &Packet::new(GOAL, 0, vec![5])),
            Some(pes_world::Command::CompetitionReport {
                conn,
                report: W::Goal { scorer: 5 }
            })
        );
        assert_eq!(command(conn, &Packet::new(GOAL, 0, vec![])), None);
        assert_eq!(command(conn, &Packet::new(ENTER_MATCH, 0, vec![])), None);
    }

    #[test]
    fn enter_has_no_body() {
        assert_eq!(parse(ENTER_MATCH, &[]), Some(Report::Enter));
        assert_eq!(parse(ENTER_MATCH, &[0]), None);
    }

    #[test]
    fn replies_are_the_next_id_with_a_status() {
        let mut out = PacketBuf::new();
        assert!(handle(&Packet::new(GOAL, 0, vec![3]), &mut out));
        assert!(handle(&Packet::new(GOAL, 0, vec![]), &mut out));
        assert!(!handle(&Packet::new(0x8110, 0, vec![]), &mut out));
        let sent: Vec<_> = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
        assert_eq!(
            sent,
            vec![
                (0x8151, vec![0, 0, 0, 0]),
                (0x8151, vec![0xff, 0xff, 0xff, 0xff])
            ]
        );
    }
}
