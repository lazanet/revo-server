//! Write the running executable's image to a file, from inside the process.
//!
//! Some clients keep their code encrypted on disk and decrypt it at start-up,
//! so the only readable copy is in the running process. Reading it from outside
//! needs ptrace, and with Yama's `ptrace_scope` at 1 only an ancestor may: a
//! game Steam starts, or one the compatibility layer starts through its Steam wrapper (which
//! leaves PES 2021 parented to init, observed), has none. This DLL is already
//! inside the process, and a process may always read its own memory.
//!
//! The file is flat: byte 0 is the image base and the length is the image's
//! size in memory, so an address in the running game is an offset into the
//! file. Pages that cannot be read (not committed, no access, or guard pages)
//! are written as zeroes and counted in the log rather than shifting what
//! follows.

use std::ffi::c_void;
use std::io::Write;

use crate::log::log_line;
use crate::sys::*;

struct Job {
    path: String,
    seconds: u32,
}

/// Start a thread that waits `seconds`, then writes the image to `path`.
pub fn arm(path: String, seconds: u32) {
    log_line(&format!(
        "dump: the image will be written to {path} in {seconds}s"
    ));
    let job = Box::into_raw(Box::new(Job { path, seconds }));
    let mut id = 0u32;
    let thread =
        unsafe { CreateThread(std::ptr::null_mut(), 0, run, job as *mut c_void, 0, &mut id) };
    if thread.is_null() {
        log_line("dump: no thread, so no dump");
        drop(unsafe { Box::from_raw(job) });
    } else {
        unsafe { CloseHandle(thread) };
    }
}

unsafe extern "system" fn run(param: *mut c_void) -> u32 {
    let job = Box::from_raw(param as *mut Job);
    Sleep(job.seconds.saturating_mul(1000));
    match write_image(&job.path) {
        Ok((size, unreadable)) => log_line(&format!(
            "dump: wrote {size:#x} bytes to {}, {unreadable:#x} of them unreadable and zeroed",
            job.path
        )),
        Err(e) => log_line(&format!("dump: {} failed: {e}", job.path)),
    }
    0
}

/// The executable's base and its `SizeOfImage`, read from its own headers.
unsafe fn image_bounds() -> Option<(usize, usize)> {
    let base = GetModuleHandleA(std::ptr::null()) as *const u8;
    if base.is_null() {
        return None;
    }
    let nt = std::ptr::read_unaligned(base.add(0x3c) as *const u32) as usize;
    let size = std::ptr::read_unaligned(base.add(nt + 24 + 56) as *const u32) as usize;
    Some((base as usize, size))
}

unsafe fn write_image(path: &str) -> std::io::Result<(usize, usize)> {
    let (base, size) = image_bounds().ok_or_else(|| std::io::Error::other("no image"))?;
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut unreadable = 0usize;
    let mut cursor = base;
    let end = base + size;
    let zeroes = vec![0u8; 1 << 16];
    while cursor < end {
        let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        let got = VirtualQuery(
            cursor as *const c_void,
            &mut info,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        );
        let region_end = if got == 0 {
            end
        } else {
            (info.base as usize + info.region_size).min(end)
        };
        let len = region_end.saturating_sub(cursor).max(1);
        let readable = got != 0
            && info.state == MEM_COMMIT
            && info.protect & PAGE_NOACCESS == 0
            && info.protect & PAGE_GUARD == 0
            && info.protect != 0;
        if readable {
            out.write_all(std::slice::from_raw_parts(cursor as *const u8, len))?;
        } else {
            unreadable += len;
            let mut left = len;
            while left > 0 {
                let n = left.min(zeroes.len());
                out.write_all(&zeroes[..n])?;
                left -= n;
            }
        }
        cursor += len;
    }
    out.flush()?;
    Ok((size, unreadable))
}
