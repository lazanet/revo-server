//! Capture files (`corpus/**/raw`, `corpus/seam`, `corpus/lobby`,
//! `corpus/login`, `corpus/news`, `corpus/five`) are recordings of real
//! traffic and are not part of this repository. A test that needs one calls
//! `capture` and skips cleanly when it comes back `None`, instead of
//! failing a checkout that does not have the file.

use std::path::PathBuf;

#[allow(dead_code)]
pub fn capture(path: &str) -> Option<String> {
    let full = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus")
        .join(path);
    match std::fs::read_to_string(&full) {
        Ok(text) => Some(text),
        Err(_) => {
            eprintln!("skipped: capture {} not present", full.display());
            None
        }
    }
}
pub mod samples;
