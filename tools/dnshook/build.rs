fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    // 32-bit Windows decorates stdcall exports as `Name@20`. The real dinput8
    // exports an undecorated `DirectInput8Create`, so a client linking against
    // our proxy by name would not find it without this.
    if std::env::var("TARGET").as_deref() == Ok("i686-pc-windows-gnu") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,--kill-at");
    }
}
