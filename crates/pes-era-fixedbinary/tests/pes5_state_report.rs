//! PES5's `0x436a`: the match state report.
//!
//! READ from `pes5.exe`: the sender `0x83cd00` is called by `0x496990`, which
//! the room screens' step machine reaches when the state it last sent
//! (`0x3b7cc7c`) differs from the current one (`0x3b7cc7d`), the shape of the
//! PES6 client's `0x4377` report. The reply `0x436b` carries a u32 status
//! (parser `0x83cd60`).

use pes_era_fixedbinary::profile_pes5::{
    Pes5Profile, MATCH_STATE_REPORT, MATCH_STATE_REPORT_REPLY,
};
use pes_proto::Packet;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Command, Message};
use pes_world::ids::ConnId;

fn render(message: &Message) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    Pes5Profile::new().render(message, &mut out);
    out.iter().map(|(id, body)| (id, body.to_vec())).collect()
}

fn parse(body: &[u8]) -> Parsed {
    Pes5Profile::new().parse(
        ConnId(1),
        &Packet::new(MATCH_STATE_REPORT, 1, body.to_vec()),
    )
}

#[test]
fn a_state_report_marks_the_match_as_in_play_and_never_ends_it() {
    // State 10 ends a PES6 match; PES5's values were not observed and its
    // match is recorded on `0x4370`, so no state here may end one.
    for state in [1u8, 5, 10] {
        match parse(&[state]) {
            Parsed::Command(Command::ReportMatchState {
                playing, state: s, ..
            }) => {
                assert!(playing, "state {state}");
                assert_eq!(s, state);
            }
            other => panic!("state {state} parsed as {other:?}"),
        }
    }
}

#[test]
fn state_zero_is_taken_without_starting_anything() {
    assert!(matches!(parse(&[0]), Parsed::Consumed));
}

#[test]
fn the_report_is_answered_on_0x436b_with_a_zero_status() {
    assert_eq!(
        render(&Message::MatchStateAcknowledged),
        vec![(MATCH_STATE_REPORT_REPLY, vec![0, 0, 0, 0])]
    );
}

#[test]
fn a_setup_that_lost_a_player_leaves_the_match_screen_on_0x4375() {
    assert_eq!(
        render(&Message::RoomSetupAbandoned),
        vec![(0x4375, Vec::new())]
    );
}
