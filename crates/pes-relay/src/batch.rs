//! `recvmmsg` and `sendmmsg` for the forwarding loop (Linux).
//!
//! A relayed pair forwards every datagram with one `recvfrom` and one
//! `sendto`, plus the readiness wakeup in front of each. On a share of a core
//! as small as 1/8, the system calls are most of what forwarding costs, and
//! datagrams for one match arrive in bursts (a frame's worth of input from each
//! peer). This reads up to [`DEFAULT_BATCH`] queued datagrams in one call and
//! writes the admitted ones out in one call.
//!
//! The sockets stay tokio's: readiness comes from `readable()`/`writable()`
//! and the raw call runs inside `try_io`, so a spurious wakeup clears readiness
//! and waits again rather than spinning. Order is preserved within a batch.

use std::io;
use std::mem::MaybeUninit;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::os::fd::AsRawFd;

use tokio::io::Interest;
use tokio::net::UdpSocket;

/// Datagrams read or written per system call.
///
/// CHOSEN. Sixteen covers a burst from a peer sending 60 times a second
/// through a stalled second without a second call, and keeps a task's two
/// buffers at 64 KiB. The cost of a larger batch is memory per task, and the
/// gain flattens once a call returns a full batch only under a flood.
pub const DEFAULT_BATCH: usize = 16;

/// Most a batch can hold. The kernel argument arrays live on the stack.
pub const MAX_BATCH: usize = 64;

/// Datagrams received in one call, with their sources.
pub struct RecvBatch {
    buffers: Box<[u8]>,
    capacity: usize,
    datagram_len: usize,
    lens: Vec<usize>,
    sources: Vec<Option<SocketAddr>>,
    got: usize,
}

impl RecvBatch {
    /// A batch of up to `capacity` datagrams of up to `datagram_len` bytes.
    /// Longer datagrams are truncated by the kernel, as `recv_from` into a
    /// buffer of that size would.
    pub fn new(capacity: usize, datagram_len: usize) -> Self {
        let capacity = capacity.clamp(1, MAX_BATCH);
        Self {
            buffers: vec![0u8; capacity * datagram_len].into_boxed_slice(),
            capacity,
            datagram_len,
            lens: vec![0; capacity],
            sources: vec![None; capacity],
            got: 0,
        }
    }

    /// Wait until at least one datagram is queued, then read up to the batch
    /// size. Returns how many were read, never zero.
    pub async fn recv(&mut self, socket: &UdpSocket) -> io::Result<usize> {
        loop {
            socket.readable().await?;
            match socket.try_io(Interest::READABLE, || self.recv_now(socket.as_raw_fd())) {
                Ok(0) => continue,
                Ok(n) => return Ok(n),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(e) => return Err(e),
            }
        }
    }

    /// The `i`th datagram of the last [`recv`](Self::recv) and where it came
    /// from. `None` source means the kernel gave an address family this does
    /// not know; such a datagram cannot belong to a latched player.
    pub fn datagram(&self, i: usize) -> (&[u8], Option<SocketAddr>) {
        debug_assert!(i < self.got);
        let start = i * self.datagram_len;
        (&self.buffers[start..start + self.lens[i]], self.sources[i])
    }

    fn recv_now(&mut self, fd: i32) -> io::Result<usize> {
        let n = self.capacity;
        let mut names = scratch::<libc::sockaddr_storage>();
        let mut iov = scratch::<libc::iovec>();
        let mut hdr = scratch::<libc::mmsghdr>();
        for i in 0..n {
            // SAFETY: zero is a valid value of each of these C structs.
            let (name, iv, h) = unsafe {
                (
                    zeroed_entry(&mut names, i) as *mut libc::sockaddr_storage,
                    zeroed_entry(&mut iov, i) as *mut libc::iovec,
                    zeroed_entry(&mut hdr, i),
                )
            };
            // SAFETY: `iv` points at the entry just zeroed, and is not
            // aliased by `h`, which is a different array.
            unsafe {
                (*iv).iov_base = self.buffers[i * self.datagram_len..].as_mut_ptr().cast();
                (*iv).iov_len = self.datagram_len;
            }
            h.msg_hdr.msg_name = name.cast();
            h.msg_hdr.msg_namelen = std::mem::size_of::<libc::sockaddr_storage>() as _;
            h.msg_hdr.msg_iov = iv;
            h.msg_hdr.msg_iovlen = 1;
        }
        // SAFETY: `hdr[..n]` is initialised above and points at `names`,
        // `iov` and `buffers`, all of which outlive the call and are not
        // touched while it runs.
        let r = unsafe {
            libc::recvmmsg(
                fd,
                hdr.as_mut_ptr().cast(),
                n as _,
                libc::MSG_DONTWAIT as _,
                std::ptr::null_mut(),
            )
        };
        if r < 0 {
            return Err(io::Error::last_os_error());
        }
        let r = r as usize;
        for i in 0..r {
            // SAFETY: the kernel filled the first `r` of the `n` initialised.
            let (h, name) = unsafe { (hdr[i].assume_init_ref(), names[i].assume_init_ref()) };
            self.lens[i] = (h.msg_len as usize).min(self.datagram_len);
            self.sources[i] = from_sockaddr(name, h.msg_hdr.msg_namelen as usize);
        }
        self.got = r;
        Ok(r)
    }
}

// SAFETY: the only raw pointers are built inside `recv_now` and dropped
// before it returns; the struct itself holds plain owned data.
unsafe impl Send for RecvBatch {}

/// An array of `MAX_BATCH` unset values of `T`. Only the entries a call
/// writes (the first `n`) are read, and the kernel is handed only those.
/// Zeroing all of them is 12 KiB of stores for every call, which a single
/// queued datagram does not need.
fn scratch<T>() -> [MaybeUninit<T>; MAX_BATCH] {
    [const { MaybeUninit::uninit() }; MAX_BATCH]
}

/// Entry `i` of `a`, zeroed and ready to fill.
///
/// # Safety
/// All-zero must be a valid `T`; true of the C structs this is used on.
unsafe fn zeroed_entry<T>(a: &mut [MaybeUninit<T>; MAX_BATCH], i: usize) -> &mut T {
    a[i] = MaybeUninit::zeroed();
    // SAFETY: just written; the caller vouches that zero is valid.
    unsafe { a[i].assume_init_mut() }
}

/// Datagrams to write in one call, each to its own destination.
pub struct SendBatch {
    arena: Box<[u8]>,
    capacity: usize,
    datagram_len: usize,
    lens: Vec<usize>,
    dests: Vec<Option<SocketAddr>>,
    count: usize,
    /// What the last flush did with each datagram; kept to be reused.
    results: Vec<Result<(), io::Error>>,
}

impl SendBatch {
    pub fn new(capacity: usize, datagram_len: usize) -> Self {
        let capacity = capacity.clamp(1, MAX_BATCH);
        Self {
            arena: vec![0u8; capacity * datagram_len].into_boxed_slice(),
            capacity,
            datagram_len,
            lens: vec![0; capacity],
            dests: vec![None; capacity],
            count: 0,
            results: Vec::with_capacity(capacity),
        }
    }

    pub fn clear(&mut self) {
        self.count = 0;
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Queue a copy of `payload` for `to`. `false` when the batch is full or
    /// the payload is longer than a slot, and nothing was queued.
    pub fn push(&mut self, payload: &[u8], to: SocketAddr) -> bool {
        if self.count == self.capacity || payload.len() > self.datagram_len {
            return false;
        }
        let at = self.count * self.datagram_len;
        self.arena[at..at + payload.len()].copy_from_slice(payload);
        self.lens[self.count] = payload.len();
        self.dests[self.count] = Some(to);
        self.count += 1;
        true
    }

    /// Write everything queued, in order. Returns, per queued datagram,
    /// whether it was sent. A datagram the kernel refuses is skipped and the
    /// rest still go, as separate `send_to` calls would have: on a
    /// connectionless socket one failure says nothing about the next.
    pub async fn flush(&mut self, socket: &UdpSocket) -> io::Result<&[Result<(), io::Error>]> {
        let mut results = std::mem::take(&mut self.results);
        results.clear();
        let mut next = 0;
        while next < self.count {
            socket.writable().await?;
            match socket.try_io(Interest::WRITABLE, || {
                self.send_now(socket.as_raw_fd(), next)
            }) {
                Ok(0) => continue,
                Ok(sent) => {
                    results.extend((0..sent).map(|_| Ok(())));
                    next += sent;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                // The message at `next` is the one that failed.
                Err(e) => {
                    results.push(Err(e));
                    next += 1;
                }
            }
        }
        self.results = results;
        Ok(&self.results)
    }

    fn send_now(&mut self, fd: i32, from: usize) -> io::Result<usize> {
        let n = self.count - from;
        let mut names = scratch::<libc::sockaddr_storage>();
        let mut iov = scratch::<libc::iovec>();
        let mut hdr = scratch::<libc::mmsghdr>();
        for i in 0..n {
            let at = from + i;
            let Some(dest) = self.dests[at] else {
                return Err(io::Error::from(io::ErrorKind::InvalidInput));
            };
            // SAFETY: zero is a valid value of each of these C structs.
            let (name, iv, h) = unsafe {
                (
                    zeroed_entry(&mut names, i),
                    zeroed_entry(&mut iov, i) as *mut libc::iovec,
                    zeroed_entry(&mut hdr, i),
                )
            };
            let len = to_sockaddr(dest, name);
            // SAFETY: `iv` points at the entry just zeroed.
            unsafe {
                (*iv).iov_base = self.arena[at * self.datagram_len..].as_ptr() as *mut _;
                (*iv).iov_len = self.lens[at];
            }
            h.msg_hdr.msg_name = (name as *mut libc::sockaddr_storage).cast();
            h.msg_hdr.msg_namelen = len as _;
            h.msg_hdr.msg_iov = iv;
            h.msg_hdr.msg_iovlen = 1;
        }
        // SAFETY: as in `recv_now`; the kernel only reads the iovec payloads.
        let r =
            unsafe { libc::sendmmsg(fd, hdr.as_mut_ptr().cast(), n as _, libc::MSG_DONTWAIT as _) };
        if r < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(r as usize)
    }
}

// SAFETY: as for `RecvBatch`.
unsafe impl Send for SendBatch {}

fn from_sockaddr(storage: &libc::sockaddr_storage, len: usize) -> Option<SocketAddr> {
    match storage.ss_family as i32 {
        libc::AF_INET if len >= std::mem::size_of::<libc::sockaddr_in>() => {
            // SAFETY: the family says the storage holds a `sockaddr_in`.
            let a = unsafe { &*(storage as *const _ as *const libc::sockaddr_in) };
            Some(SocketAddr::V4(SocketAddrV4::new(
                Ipv4Addr::from(a.sin_addr.s_addr.to_ne_bytes()),
                u16::from_be(a.sin_port),
            )))
        }
        libc::AF_INET6 if len >= std::mem::size_of::<libc::sockaddr_in6>() => {
            // SAFETY: the family says the storage holds a `sockaddr_in6`.
            let a = unsafe { &*(storage as *const _ as *const libc::sockaddr_in6) };
            Some(SocketAddr::V6(SocketAddrV6::new(
                Ipv6Addr::from(a.sin6_addr.s6_addr),
                u16::from_be(a.sin6_port),
                a.sin6_flowinfo,
                a.sin6_scope_id,
            )))
        }
        _ => None,
    }
}

/// Fill `storage` from `addr`; returns the length of the address written.
fn to_sockaddr(addr: SocketAddr, storage: &mut libc::sockaddr_storage) -> usize {
    match addr {
        SocketAddr::V4(a) => {
            // SAFETY: `sockaddr_storage` is large and aligned enough for a
            // `sockaddr_in`.
            let out = unsafe { &mut *(storage as *mut _ as *mut libc::sockaddr_in) };
            out.sin_family = libc::AF_INET as _;
            out.sin_port = a.port().to_be();
            out.sin_addr.s_addr = u32::from_ne_bytes(a.ip().octets());
            std::mem::size_of::<libc::sockaddr_in>()
        }
        SocketAddr::V6(a) => {
            // SAFETY: as above, for a `sockaddr_in6`.
            let out = unsafe { &mut *(storage as *mut _ as *mut libc::sockaddr_in6) };
            out.sin6_family = libc::AF_INET6 as _;
            out.sin6_port = a.port().to_be();
            out.sin6_flowinfo = a.flowinfo();
            out.sin6_addr.s6_addr = a.ip().octets();
            out.sin6_scope_id = a.scope_id();
            std::mem::size_of::<libc::sockaddr_in6>()
        }
    }
}
