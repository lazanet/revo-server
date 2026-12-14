//! Extract one file from a CPK, unwrapping its ESYS wrapper if present.
//!
//!     cargo run -p pes-gamedata --example extract -- <cpk> <path in cpk> <out>
use std::path::Path;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let cpk = pes_gamedata::cpk::Cpk::open(Path::new(&a[0])).unwrap();
    let e = cpk.find(&a[1]).expect("path not in archive");
    let raw = cpk.read(e).unwrap();
    let data = pes_gamedata::esys::unwrap(&raw).unwrap_or(raw);
    std::fs::write(&a[2], data).unwrap();
}
