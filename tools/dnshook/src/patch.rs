//! Byte patches to the running executable's code, for a client that only
//! runs under the compatibility layer with one instruction changed and whose file on disk cannot
//! carry the change because it is packed.
//!
//! Each `[[patch]]` names an address, the bytes expected there and the bytes
//! to write. A patch is written only over its exact expected bytes, so a
//! different build of the executable is left alone and the log says so. A
//! packed image fills its code in at start-up, so the bytes are looked for
//! until they appear (or the patch is found already applied), for at most
//! [`GIVE_UP_MS`].

use serde::Deserialize;

/// How long to wait for a packed image to put the expected bytes in place.
pub const GIVE_UP_MS: u32 = 60_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Patch {
    pub address: usize,
    pub expect: Vec<u8>,
    pub bytes: Vec<u8>,
    /// What the patch is for, for the log.
    pub note: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawPatch {
    /// A hex string (`"0xa8a655"`), because a TOML integer reads as decimal
    /// and addresses are always written in hex.
    address: String,
    expect: String,
    bytes: String,
    #[serde(default)]
    note: String,
    /// Executable file names this applies to, as a server entry's `exe`.
    #[serde(default)]
    exe: Vec<String>,
}

fn hex_bytes(s: &str) -> Result<Vec<u8>, String> {
    let digits: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.is_empty() || !digits.len().is_multiple_of(2) {
        return Err(format!("`{s}` is not an even run of hex digits"));
    }
    (0..digits.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).map_err(|_| format!("`{s}` is not hex")))
        .collect()
}

impl RawPatch {
    pub fn exe(&self) -> &[String] {
        &self.exe
    }

    pub fn compile(&self) -> Result<Patch, String> {
        let a = self.address.trim();
        let address = usize::from_str_radix(a.strip_prefix("0x").unwrap_or(a), 16)
            .map_err(|_| format!("patch address `{a}` is not hex"))?;
        let expect = hex_bytes(&self.expect)?;
        let bytes = hex_bytes(&self.bytes)?;
        if expect.len() != bytes.len() {
            return Err(format!(
                "patch at {address:#x}: `expect` and `bytes` differ in length"
            ));
        }
        Ok(Patch {
            address,
            expect,
            bytes,
            note: self.note.clone(),
        })
    }
}

#[cfg(windows)]
mod apply {
    use std::ffi::c_void;

    use super::{Patch, GIVE_UP_MS};
    use crate::log::log_line;
    use crate::sys::*;

    const PAGE_EXECUTE_READWRITE: u32 = 0x40;

    pub unsafe fn readable(address: usize, len: usize) -> bool {
        let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        let got = VirtualQuery(
            address as *const c_void,
            &mut info,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        );
        got != 0
            && info.state == MEM_COMMIT
            && info.protect & PAGE_NOACCESS == 0
            && info.protect & PAGE_GUARD == 0
            && info.protect != 0
            && address + len <= info.base as usize + info.region_size
    }

    pub enum Outcome {
        Written,
        AlreadyThere,
        NotYet,
    }

    pub unsafe fn try_one(p: &Patch) -> Outcome {
        if !readable(p.address, p.expect.len()) {
            return Outcome::NotYet;
        }
        let here = std::slice::from_raw_parts(p.address as *const u8, p.expect.len());
        if here == p.bytes.as_slice() {
            return Outcome::AlreadyThere;
        }
        if here != p.expect.as_slice() {
            return Outcome::NotYet;
        }
        let mut old = 0u32;
        if VirtualProtect(
            p.address as *mut c_void,
            p.bytes.len(),
            PAGE_EXECUTE_READWRITE,
            &mut old,
        ) == 0
        {
            return Outcome::NotYet;
        }
        std::ptr::copy_nonoverlapping(p.bytes.as_ptr(), p.address as *mut u8, p.bytes.len());
        let mut ignored = 0u32;
        VirtualProtect(p.address as *mut c_void, p.bytes.len(), old, &mut ignored);
        Outcome::Written
    }

    struct Job(Vec<Patch>);

    /// Apply what can be applied now, and leave a thread looking for the rest.
    pub fn arm(patches: Vec<Patch>) {
        let mut left = Vec::new();
        for p in patches {
            match unsafe { try_one(&p) } {
                Outcome::Written => {
                    log_line(&format!("patch: wrote {:#x} ({})", p.address, p.note))
                }
                Outcome::AlreadyThere => log_line(&format!(
                    "patch: {:#x} already patched ({})",
                    p.address, p.note
                )),
                Outcome::NotYet => left.push(p),
            }
        }
        if left.is_empty() {
            return;
        }
        let job = Box::into_raw(Box::new(Job(left)));
        let mut id = 0u32;
        let thread =
            unsafe { CreateThread(std::ptr::null_mut(), 0, run, job as *mut c_void, 0, &mut id) };
        if thread.is_null() {
            log_line("patch: no thread; the remaining patches are not applied");
            drop(unsafe { Box::from_raw(job) });
        } else {
            unsafe { CloseHandle(thread) };
        }
    }

    unsafe extern "system" fn run(param: *mut c_void) -> u32 {
        let mut job = Box::from_raw(param as *mut Job);
        let start = GetTickCount();
        while !job.0.is_empty() && GetTickCount().wrapping_sub(start) < GIVE_UP_MS {
            job.0.retain(|p| match try_one(p) {
                Outcome::Written => {
                    log_line(&format!("patch: wrote {:#x} ({})", p.address, p.note));
                    false
                }
                Outcome::AlreadyThere => {
                    log_line(&format!(
                        "patch: {:#x} already patched ({})",
                        p.address, p.note
                    ));
                    false
                }
                Outcome::NotYet => true,
            });
            Sleep(1);
        }
        for p in &job.0 {
            log_line(&format!(
                "patch: {:#x} never held the expected bytes; not applied ({}). A different build?",
                p.address, p.note
            ));
        }
        0
    }
}

#[cfg(windows)]
pub use apply::{arm, readable};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_parses_and_refuses_mismatched_lengths() {
        let raw = RawPatch {
            address: "0xa8a655".into(),
            expect: "10".into(),
            bytes: "00".into(),
            note: String::new(),
            exe: Vec::new(),
        };
        let p = raw.compile().unwrap();
        assert_eq!(
            (p.address, p.expect, p.bytes),
            (0xa8a655, vec![0x10], vec![0x00])
        );
        let bad = RawPatch {
            address: "a8a655".into(),
            expect: "6a10".into(),
            bytes: "00".into(),
            note: String::new(),
            exe: Vec::new(),
        };
        assert!(bad.compile().is_err());
    }
}
