//! Records a build identifier for the public status block: `PES_BUILD_ID`
//! from the environment when set, else the short git commit when the source
//! is a git checkout, else nothing.

fn main() {
    println!("cargo:rerun-if-env-changed=PES_BUILD_ID");
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    let id = std::env::var("PES_BUILD_ID")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            let out = std::process::Command::new("git")
                .args(["rev-parse", "--short=8", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())?;
            Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
        });
    if let Some(id) = id {
        println!("cargo:rustc-env=PES_BUILD_ID={id}");
    }
}
