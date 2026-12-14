//! Write the copies `fl27-online.dll` would build, from an FL27 `Data` folder.
//!
//!     fl27-online-patch <FL27 Data dir> <out dir>
//!
//! For checking the patches against a player's files without starting the
//! game. The game folder is only read.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("usage: fl27-online-patch <FL27 Data dir> <out dir>");
        std::process::exit(2);
    }
    let (data, out) = (
        std::path::Path::new(&args[1]),
        std::path::Path::new(&args[2]),
    );
    let mut failed = false;
    for name in pes_fl27_online::patches::ARCHIVES {
        let bytes = match std::fs::read(data.join(name)) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("{name}: {e}");
                failed = true;
                continue;
            }
        };
        match pes_fl27_online::patches::patch_archive(name, &bytes).expect("listed archive") {
            Ok(patched) => {
                std::fs::write(out.join(name), &patched).expect("writable out dir");
                println!("{name}: {} -> {} bytes", bytes.len(), patched.len());
            }
            Err(e) => {
                eprintln!("{name}: {e}");
                failed = true;
            }
        }
    }
    std::process::exit(i32::from(failed));
}
