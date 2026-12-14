// Embeds retail PES 2021's top-menu layout when `vendor/topModeSelectDMM.bin`
// is present at build time (see docs/fl27-online.md). The file is the game's
// own data, so it is never committed: without it the DLL builds as before and
// leaves FL27's menu layout alone.
fn main() {
    println!("cargo::rustc-check-cfg=cfg(retail_layout)");
    println!("cargo::rerun-if-changed=vendor/topModeSelectDMM.bin");
    if std::path::Path::new("vendor/topModeSelectDMM.bin").exists() {
        println!("cargo::rustc-cfg=retail_layout");
    }
}
