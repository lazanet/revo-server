use std::path::Path;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dir = Path::new(&a[0]);
    let mut packs = vec![(0u32, dir.join("Data/dt10_x64.cpk"))];
    packs.extend(pes_gamedata::update_packs(&dir.join("download")));
    for (_, p) in &packs {
        let cpk = pes_gamedata::cpk::Cpk::open(p).unwrap();
        for f in &a[1..] {
            if let Some(e) = cpk.find(&format!("{}/{}", pes_gamedata::PESDB_DIR, f)) {
                let d = pes_gamedata::esys::unwrap(&cpk.read(e).unwrap()).unwrap();
                std::fs::write(format!("/out/{f}"), d).unwrap();
                eprintln!("{f} from {}", p.display());
            }
        }
    }
}
