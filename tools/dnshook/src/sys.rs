//! The Win32 surface this hook needs, declared by hand.
//!
//! Hand-declaring roughly twenty functions keeps the shipped DLL small and the
//! build free of a binding generator, which matters for something a server
//! operator downloads next to a game executable.

#![allow(non_camel_case_types)]

use std::ffi::c_void;

pub type HMODULE = *mut c_void;
pub type FARPROC = *const c_void;

pub const DLL_PROCESS_ATTACH: u32 = 1;
pub const PAGE_READWRITE: u32 = 0x04;

/// `WSAHOST_NOT_FOUND`. The error a real resolver returns for a name that does
/// not exist, which is what a blocked lookup should look like to the caller.
pub const WSAHOST_NOT_FOUND: i32 = 11001;

pub const MEM_COMMIT: u32 = 0x1000;
pub const PAGE_NOACCESS: u32 = 0x01;
pub const PAGE_GUARD: u32 = 0x100;

/// What `VirtualQuery` reports about one region. The 64-bit layout carries a
/// partition id and padding the 32-bit one does not, which `repr(C)` and the
/// `cfg` reproduce.
#[repr(C)]
pub struct MEMORY_BASIC_INFORMATION {
    pub base: *mut c_void,
    pub allocation_base: *mut c_void,
    pub allocation_protect: u32,
    #[cfg(target_pointer_width = "64")]
    pub partition_id: u16,
    pub region_size: usize,
    pub state: u32,
    pub protect: u32,
    pub kind: u32,
}

pub const GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT: u32 = 0x2;
pub const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 0x4;

/// `AF_INET`, the only family this logs in full.
pub const AF_INET: u16 = 2;

/// A `sockaddr_in`, which is what a game connecting over IPv4 hands `connect`.
///
/// Declared because the useful half of "did the client dial the gate" is the
/// address it dialled, and that only exists inside this structure.
#[repr(C)]
pub struct SOCKADDR_IN {
    pub family: u16,
    /// Network byte order.
    pub port: u16,
    /// Network byte order.
    pub addr: u32,
    pub zero: [u8; 8],
}

/// Win32's broken-down time. Field order is fixed by the ABI, and
/// `day_of_week` sits between month and day, which is the easy one to get
/// wrong.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SYSTEMTIME {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub milliseconds: u16,
}

/// Win32's absolute time: 100-nanosecond ticks since 1601-01-01 UTC, split
/// across two 32-bit halves because the struct predates guaranteed 64-bit
/// alignment.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FILETIME {
    pub low: u32,
    pub high: u32,
}

impl FILETIME {
    pub fn ticks(self) -> u64 {
        (self.high as u64) << 32 | self.low as u64
    }

    pub fn from_ticks(ticks: u64) -> Self {
        Self {
            low: ticks as u32,
            high: (ticks >> 32) as u32,
        }
    }
}

#[link(name = "kernel32")]
extern "system" {
    pub fn GetModuleFileNameA(module: HMODULE, out: *mut u8, size: u32) -> u32;
    pub fn GetSystemDirectoryA(out: *mut u8, size: u32) -> u32;
    pub fn GetProcAddress(module: HMODULE, name: *const u8) -> FARPROC;
    pub fn LoadLibraryA(name: *const u8) -> HMODULE;
    pub fn LoadLibraryW(name: *const u16) -> HMODULE;
    pub fn VirtualProtect(addr: *mut c_void, size: usize, new: u32, old: *mut u32) -> i32;
    pub fn GetCurrentProcess() -> *mut c_void;
    pub fn DisableThreadLibraryCalls(module: HMODULE) -> i32;
    pub fn CreateThread(
        attrs: *mut c_void,
        stack: usize,
        start: unsafe extern "system" fn(*mut c_void) -> u32,
        param: *mut c_void,
        flags: u32,
        id: *mut u32,
    ) -> *mut c_void;
    pub fn CloseHandle(handle: *mut c_void) -> i32;
    pub fn Sleep(ms: u32);
    pub fn GetTickCount() -> u32;
    pub fn GetModuleHandleA(name: *const u8) -> HMODULE;
    /// With `GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS`, the module containing an
    /// address, which is how a hook tells which module called it.
    pub fn GetModuleHandleExA(flags: u32, name: *const u8, out: *mut HMODULE) -> i32;
    pub fn GetLastError() -> u32;
    pub fn VirtualQuery(
        addr: *const c_void,
        out: *mut MEMORY_BASIC_INFORMATION,
        size: usize,
    ) -> usize;
    pub fn SetLastError(code: u32);
    /// Walks the stack without symbols, which is all that is needed to say
    /// which code called a function. Exported by kernel32 as a forward to
    /// ntdll.
    pub fn RtlCaptureStackBackTrace(
        skip: u32,
        capture: u32,
        frames: *mut *mut c_void,
        hash: *mut u32,
    ) -> u16;

    pub fn GetSystemTime(out: *mut SYSTEMTIME);
    pub fn GetLocalTime(out: *mut SYSTEMTIME);
    pub fn GetSystemTimeAsFileTime(out: *mut FILETIME);
    pub fn SystemTimeToFileTime(time: *const SYSTEMTIME, out: *mut FILETIME) -> i32;
    pub fn FileTimeToSystemTime(time: *const FILETIME, out: *mut SYSTEMTIME) -> i32;

    /// Exported from kernel32 since Windows 7, and by the compatibility layer, so the hook does
    /// not have to link psapi just to walk the module list.
    pub fn K32EnumProcessModules(
        process: *mut c_void,
        out: *mut HMODULE,
        size: u32,
        needed: *mut u32,
    ) -> i32;
}
