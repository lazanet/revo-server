# Fuzz targets

Untrusted-input decoders that have never been fuzzed before now: the two
binary framings, both key-value envelope forms, the split-message reassembly,
and the Blowfish login/body cipher. See each target's own doc comment in
`fuzz_targets/` for what it covers and why.

This directory is deliberately **not** a member of the workspace at the repo
root (its `Cargo.toml` ends in an empty `[workspace]` table, which detaches
it) - a cargo-fuzz crate needs a nightly toolchain and a sanitizer-
instrumented rebuild of every dependency, and nothing about an ordinary
`cargo build` or `cargo test` here should ever pay for that or require nightly
to be installed at all.

## Running

Requires `cargo-fuzz` (`cargo install cargo-fuzz`) and a nightly toolchain
(`rustup toolchain install nightly`).

    cargo +nightly fuzz run fixedbinary_frame_decode -- -max_total_time=30
    cargo +nightly fuzz run fixedbinary_packet_parse -- -max_total_time=30
    cargo +nightly fuzz run fixedbinary_reassembly -- -max_total_time=30
    cargo +nightly fuzz run login_decrypt -- -max_total_time=30
    cargo +nightly fuzz run kv_envelope_text -- -max_total_time=30
    cargo +nightly fuzz run kv_envelope_messagepack -- -max_total_time=30
    cargo +nightly fuzz run kv_chunk_reassembly -- -max_total_time=30

A crash is written under `artifacts/<target>/`. Turn it into a permanent
regression test the same way an existing one in this codebase would: read the
crashing input, work out what property broke, and add a case asserting that
property to the relevant crate's own test suite (`crates/pes-proto/src/*.rs`,
`crates/pes-era-keyvalue/src/envelope.rs`, or
`crates/pes-era-fixedbinary/tests/`) - not a fixture kept only in this
directory, so `cargo test --workspace` catches a regression without anyone
needing to run a fuzzer again.

## Round-trip tests instead, in ordinary `cargo test`

A fuzz target answers "does this ever panic or read out of bounds", run for
as long as someone remembers to run it. The bounded proptest-style round-trip
tests in `crates/pes-proto/tests/roundtrip_fuzz.rs` and
`crates/pes-era-keyvalue/tests/envelope_roundtrip_fuzz.rs` answer a related
but different question - "does encode-then-decode always recover the
original, over thousands of generated inputs" - every time `cargo test
--workspace` runs, with no separate toolchain or invocation. They are not a
substitute for the targets above, which explore inputs no round-trip property
would generate (a decoder is not handed only its own encoder's output on a
real port); the two are complementary.
