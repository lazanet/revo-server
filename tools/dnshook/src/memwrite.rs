//! Bytes written into the running executable's data, once the object that
//! holds them exists.
//!
//! PES 2014's menu item builder (0x851010) leaves out the online modes while
//! five bytes of the global system object are zero (READ, `docs/pes2014-bringup.md`).
//! The executable has no code that stores to them, so nothing in the client
//! turns them on. A `[[memory_write]]` entry names the global that holds the
//! object's address, an offset into the object and the bytes to put there.
//!
//! Three guards keep it from touching a build it was not written for or
//! another game sharing the folder: the entry is scoped to named executables
//! (and must name at least one), the image must hold `verify` at
//! `verify_address` before anything is written, and the write only happens
//! through a pointer that is non-zero and points at readable memory.
//!
//! The object is built after start-up, so a thread polls every [`POLL_MS`]. It
//! writes once, then writes again only if the bytes have gone back to zero or
//! the pointer now names a different object, and it stops after [`GIVE_UP_MS`].
//! The pointer is read as 4 bytes: this is for 32-bit executables.

use serde::Deserialize;

/// Poll period. The object appears during start-up; nothing needs it sooner.
pub const POLL_MS: u32 = 100;
/// How long after start the thread keeps watching (10 minutes, CHOSEN).
pub const GIVE_UP_MS: u32 = 600_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryWrite {
    /// Address of the 32-bit global holding the object's address.
    pub pointer: u32,
    /// Offset of the first byte inside that object.
    pub offset: u32,
    pub bytes: Vec<u8>,
    /// Address and expected bytes identifying the build.
    pub verify_address: u32,
    pub verify: Vec<u8>,
    pub note: String,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawMemoryWrite {
    /// Executable file name or names; required.
    exe: OneOrMany,
    /// TOML hex integers (`0x2101e98`) are accepted as written.
    pointer: u32,
    offset: u32,
    bytes: Vec<u8>,
    verify_address: u32,
    /// Hex digits, e.g. `"558bec83ec18"`.
    verify: String,
    #[serde(default)]
    note: String,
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

impl RawMemoryWrite {
    pub fn exes(&self) -> Vec<String> {
        match &self.exe {
            OneOrMany::One(s) => vec![s.clone()],
            OneOrMany::Many(v) => v.clone(),
        }
    }

    pub fn compile(&self) -> Result<MemoryWrite, String> {
        if self.exes().is_empty() || self.exes().iter().any(|e| e.trim().is_empty()) {
            return Err("`exe` must name the executable this applies to".into());
        }
        if self.bytes.is_empty() {
            return Err("`bytes` is empty".into());
        }
        if self.pointer == 0 {
            return Err("`pointer` is zero".into());
        }
        Ok(MemoryWrite {
            pointer: self.pointer,
            offset: self.offset,
            bytes: self.bytes.clone(),
            verify_address: self.verify_address,
            verify: hex_bytes(&self.verify)?,
            note: self.note.clone(),
        })
    }
}

/// What the polling loop needs from the process. A fake stands in for tests.
pub trait Memory {
    /// `len` bytes at `address`, or `None` if any of them is unreadable.
    fn read(&mut self, address: u32, len: usize) -> Option<Vec<u8>>;
    fn write(&mut self, address: u32, bytes: &[u8]) -> bool;
}

/// Progress of one entry.
#[derive(Debug)]
pub struct Writer {
    entry: MemoryWrite,
    verified: bool,
    mismatch_logged: bool,
    /// Object address last written, to notice a replacement object.
    last_object: Option<u32>,
    pub writes: u32,
}

impl Writer {
    pub fn new(entry: MemoryWrite) -> Self {
        Writer {
            entry,
            verified: false,
            mismatch_logged: false,
            last_object: None,
            writes: 0,
        }
    }

    /// One poll. Returns the log lines it wants written.
    pub fn poll(&mut self, mem: &mut dyn Memory) -> Vec<String> {
        let mut log = Vec::new();
        let e = &self.entry;
        if !self.verified {
            match mem.read(e.verify_address, e.verify.len()) {
                Some(here) if here == e.verify => {
                    self.verified = true;
                    log.push(format!(
                        "memory_write: image check passed at {:#x} ({})",
                        e.verify_address, e.note
                    ));
                }
                Some(_) if !self.mismatch_logged => {
                    // A packed image fills its code in late, so this is not yet final.
                    self.mismatch_logged = true;
                    log.push(format!(
                        "memory_write: {:#x} does not hold the expected bytes yet; waiting ({})",
                        e.verify_address, e.note
                    ));
                    return log;
                }
                _ => return log,
            }
        }
        let Some(ptr) = mem.read(e.pointer, 4) else {
            return log;
        };
        let object = u32::from_le_bytes([ptr[0], ptr[1], ptr[2], ptr[3]]);
        if object == 0 {
            return log;
        }
        let Some(target) = object.checked_add(e.offset) else {
            return log;
        };
        let Some(now) = mem.read(target, e.bytes.len()) else {
            return log;
        };
        let new_object = self.last_object != Some(object);
        if now == e.bytes {
            if new_object {
                self.last_object = Some(object);
                log.push(format!(
                    "memory_write: {target:#x} already holds the bytes (object {object:#x})"
                ));
            }
            return log;
        }
        // After the first write only a return to zero is undone; a value the
        // client chose itself is left alone.
        if !new_object && now.iter().any(|b| *b != 0) {
            return log;
        }
        if mem.write(target, &e.bytes) {
            self.last_object = Some(object);
            self.writes += 1;
            log.push(format!(
                "memory_write: wrote {} bytes at {target:#x} (object {object:#x} + {:#x}), write {} ({})",
                e.bytes.len(),
                e.offset,
                self.writes,
                e.note
            ));
        } else {
            log.push(format!("memory_write: write at {target:#x} failed"));
        }
        log
    }

    pub fn verified(&self) -> bool {
        self.verified
    }

    /// The line logged when the time is up.
    pub fn give_up_line(&self) -> String {
        if self.verified {
            format!(
                "memory_write: stopped watching after {} write(s)",
                self.writes
            )
        } else {
            format!(
                "memory_write: refused; {:#x} never held the expected bytes. A different build? ({})",
                self.entry.verify_address, self.entry.note
            )
        }
    }
}

#[cfg(all(windows, target_pointer_width = "32"))]
mod run {
    use std::ffi::c_void;

    use super::{Memory, MemoryWrite, Writer, GIVE_UP_MS, POLL_MS};
    use crate::log::log_line;
    use crate::sys::*;

    struct Process;

    impl Memory for Process {
        fn read(&mut self, address: u32, len: usize) -> Option<Vec<u8>> {
            let a = address as usize;
            if !unsafe { crate::patch::readable(a, len) } {
                return None;
            }
            Some(unsafe { std::slice::from_raw_parts(a as *const u8, len) }.to_vec())
        }

        fn write(&mut self, address: u32, bytes: &[u8]) -> bool {
            let a = address as usize as *mut c_void;
            unsafe {
                let mut old = 0u32;
                if VirtualProtect(a, bytes.len(), PAGE_READWRITE, &mut old) == 0 {
                    return false;
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), a as *mut u8, bytes.len());
                let mut ignored = 0u32;
                VirtualProtect(a, bytes.len(), old, &mut ignored);
            }
            true
        }
    }

    struct Job(Vec<MemoryWrite>);

    pub fn arm(entries: Vec<MemoryWrite>) {
        let job = Box::into_raw(Box::new(Job(entries)));
        let mut id = 0u32;
        let thread =
            unsafe { CreateThread(std::ptr::null_mut(), 0, run, job as *mut c_void, 0, &mut id) };
        if thread.is_null() {
            log_line("memory_write: no thread; nothing is written");
            drop(unsafe { Box::from_raw(job) });
        } else {
            unsafe { CloseHandle(thread) };
        }
    }

    unsafe extern "system" fn run(param: *mut c_void) -> u32 {
        let job = Box::from_raw(param as *mut Job);
        let mut writers: Vec<Writer> = job.0.into_iter().map(Writer::new).collect();
        let mut mem = Process;
        let start = GetTickCount();
        while GetTickCount().wrapping_sub(start) < GIVE_UP_MS {
            for w in &mut writers {
                for line in w.poll(&mut mem) {
                    log_line(&line);
                }
            }
            Sleep(POLL_MS);
        }
        for w in &writers {
            log_line(&w.give_up_line());
        }
        0
    }
}

#[cfg(all(windows, target_pointer_width = "32"))]
pub use run::arm;

/// The 64-bit build cannot address these entries (the pointer is 32-bit), so
/// it says so and does nothing.
#[cfg(all(windows, not(target_pointer_width = "32")))]
pub fn arm(entries: Vec<MemoryWrite>) {
    crate::log::log_line(&format!(
        "memory_write: {} entr(ies) ignored; they apply to 32-bit executables",
        entries.len()
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Fake {
        mem: BTreeMap<u32, u8>,
        writes: u32,
    }

    impl Fake {
        fn put(&mut self, at: u32, bytes: &[u8]) {
            for (i, b) in bytes.iter().enumerate() {
                self.mem.insert(at + i as u32, *b);
            }
        }
    }

    impl Memory for Fake {
        fn read(&mut self, address: u32, len: usize) -> Option<Vec<u8>> {
            (0..len as u32)
                .map(|i| self.mem.get(&(address + i)).copied())
                .collect()
        }
        fn write(&mut self, address: u32, bytes: &[u8]) -> bool {
            self.writes += 1;
            self.put(address, bytes);
            true
        }
    }

    const TOML: &str = r#"
exe = "pes2014.exe"
pointer = 0x2101e98
offset = 0x3c
bytes = [1,1,1,1,1]
verify_address = 0x851010
verify = "558bec83ec18"
"#;

    fn entry() -> MemoryWrite {
        toml::from_str::<RawMemoryWrite>(TOML)
            .unwrap()
            .compile()
            .unwrap()
    }

    #[test]
    fn config_parses_hex_integers_and_string_or_list_exe() {
        let e = entry();
        assert_eq!((e.pointer, e.offset), (0x2101e98, 0x3c));
        assert_eq!(e.bytes, vec![1; 5]);
        assert_eq!(e.verify, vec![0x55, 0x8b, 0xec, 0x83, 0xec, 0x18]);
        let raw: RawMemoryWrite =
            toml::from_str(&TOML.replace("\"pes2014.exe\"", "[\"a.exe\", \"b.exe\"]")).unwrap();
        assert_eq!(raw.exes(), vec!["a.exe", "b.exe"]);
    }

    #[test]
    fn config_requires_exe_and_verify_and_rejects_unknown_keys() {
        let no_exe = TOML.replace("exe = \"pes2014.exe\"", "");
        assert!(toml::from_str::<RawMemoryWrite>(&no_exe).is_err());
        let empty_exe = TOML.replace("\"pes2014.exe\"", "[]");
        assert!(toml::from_str::<RawMemoryWrite>(&empty_exe)
            .unwrap()
            .compile()
            .is_err());
        let no_verify = TOML.replace("verify = \"558bec83ec18\"", "");
        assert!(toml::from_str::<RawMemoryWrite>(&no_verify).is_err());
        assert!(toml::from_str::<RawMemoryWrite>(&format!("{TOML}\nextra = 1")).is_err());
        let odd = TOML.replace("558bec83ec18", "558");
        assert!(toml::from_str::<RawMemoryWrite>(&odd)
            .unwrap()
            .compile()
            .is_err());
    }

    fn image(f: &mut Fake) {
        f.put(0x851010, &[0x55, 0x8b, 0xec, 0x83, 0xec, 0x18]);
        f.put(0x2101e98, &[0, 0, 0, 0]);
    }

    #[test]
    fn refuses_a_different_build() {
        let mut f = Fake::default();
        f.put(0x851010, &[0x90; 6]);
        f.put(0x2101e98, &0x5000u32.to_le_bytes());
        f.put(0x5000, &[0; 0x50]);
        let mut w = Writer::new(entry());
        for _ in 0..5 {
            w.poll(&mut f);
        }
        assert_eq!(f.writes, 0);
        assert!(!w.verified());
        assert!(w.give_up_line().contains("refused"));
    }

    #[test]
    fn waits_for_the_object_then_writes_once() {
        let mut f = Fake::default();
        image(&mut f);
        let mut w = Writer::new(entry());
        w.poll(&mut f);
        assert_eq!(f.writes, 0, "pointer still zero");
        f.put(0x2101e98, &0x5000u32.to_le_bytes());
        w.poll(&mut f);
        assert_eq!(f.writes, 0, "object not readable yet");
        f.put(0x5000, &[0; 0x50]);
        let lines = w.poll(&mut f);
        assert_eq!(f.writes, 1);
        assert_eq!(lines.len(), 1);
        assert_eq!(f.read(0x503c, 5).unwrap(), vec![1; 5]);
        for _ in 0..10 {
            assert!(w.poll(&mut f).is_empty());
        }
        assert_eq!(f.writes, 1);
    }

    #[test]
    fn rewrites_only_after_a_return_to_zero_or_a_new_object() {
        let mut f = Fake::default();
        image(&mut f);
        f.put(0x2101e98, &0x5000u32.to_le_bytes());
        f.put(0x5000, &[0; 0x50]);
        let mut w = Writer::new(entry());
        w.poll(&mut f);
        // The client sets a value of its own: left alone.
        f.put(0x503c, &[2, 2, 2, 2, 2]);
        w.poll(&mut f);
        assert_eq!(f.writes, 1);
        assert_eq!(f.read(0x503c, 5).unwrap(), vec![2; 5]);
        // Back to zero: written again.
        f.put(0x503c, &[0; 5]);
        w.poll(&mut f);
        assert_eq!(f.writes, 2);
        // A replacement object is written too.
        f.put(0x2101e98, &0x6000u32.to_le_bytes());
        f.put(0x6000, &[0; 0x50]);
        w.poll(&mut f);
        assert_eq!(f.writes, 3);
        assert_eq!(f.read(0x603c, 5).unwrap(), vec![1; 5]);
    }

    #[test]
    fn bytes_already_set_cost_no_write() {
        let mut f = Fake::default();
        image(&mut f);
        f.put(0x2101e98, &0x5000u32.to_le_bytes());
        f.put(0x5000, &[0; 0x50]);
        f.put(0x503c, &[1; 5]);
        let mut w = Writer::new(entry());
        w.poll(&mut f);
        assert_eq!(f.writes, 0);
    }
}
