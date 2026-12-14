//! An empty list is left out of a MessagePack reply rather than sent as `[]`.
//!
//! **Observed on a retail PES 2017.** Its generated decoders unpack a list
//! field's value into a fresh object and walk the result. Handed an empty array
//! they get an uninitialised object back - its data pointer was an address in
//! the executable's own code - and read records out of it. The first string
//! length that comes back is around two gigabytes, the allocation fails, and
//! the `std::bad_alloc` goes unhandled: `RtlExitUserProcess` with code 3, which
//! is `abort`. The client dies with no dialog and no fault, several commands
//! after a login that looked like it worked.
//!
//! A guard rather than a unit test, because the rule belongs to the encoding
//! and any command that answers with an empty collection depends on it.

use pes_proto::kv::KvMessage;
use pes_proto::kv2021::encode_messagepack;

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn an_empty_list_is_left_out_and_the_count_beside_it_is_not() {
    let mut empty = KvMessage::new();
    empty
        .set_num("player_count", 0)
        .set_list("player_data", Vec::new());

    let bytes = encode_messagepack(&empty);
    assert!(
        !contains(&bytes, b"player_data"),
        "an empty list must not be sent"
    );
    assert!(
        contains(&bytes, b"player_count"),
        "the count still says zero"
    );
}

#[test]
fn a_list_with_records_is_still_sent() {
    let mut record = KvMessage::new();
    record.set_text("name", "somebody");
    let mut filled = KvMessage::new();
    filled.set_list("player_data", vec![record]);

    assert!(contains(&encode_messagepack(&filled), b"player_data"));
}
