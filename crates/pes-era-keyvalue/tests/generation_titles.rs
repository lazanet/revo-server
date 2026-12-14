//! PES 2017 and PES 2021 are one generation on the wire and two titles above it.
//!
//! They are separate titles because their HTTP replies differ - one reads JSON
//! where the other reads MessagePack - and identical on the gate connection.
//! Every per-title switch in the key-value layer therefore has to treat them
//! alike, and forgetting one is invisible in a library test that only exercises
//! the title it was written for.
//!
//! It is not invisible to a player. A PES 2017 client served the older record
//! forms completes nothing and reports `CODE:IDGG2`, several screens after the
//! mistake and with no numeric suffix, which by this family's own convention
//! means the TCP side rather than HTTP. That cost a client run to find.

use pes_era_keyvalue::envelope::BodyFormat;
use pes_era_keyvalue::gate::GateHandler;
use pes_proto::Title;

#[test]
fn the_generation_agrees_on_its_gate_and_its_body_format() {
    assert_eq!(
        GateHandler::for_title(Title::Pes2017),
        GateHandler::for_title(Title::Pes2021),
        "a per-title switch in the gate has been given to one and not the other",
    );
    assert_eq!(
        BodyFormat::of(Title::Pes2017),
        BodyFormat::of(Title::Pes2021),
        "the two read the same bytes on this connection",
    );
}
