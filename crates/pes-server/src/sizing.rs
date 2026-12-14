//! Sizing the process from the machine it runs on.
//!
//! The server reads its CPU and memory limits at startup, container-aware, and
//! derives the knobs that scale with them. A configured value (nonzero) or an
//! environment override always wins; zero means "pick for this host". Every
//! rule below is CHOSEN: nothing published says what a PES server needs. The
//! 19 MiB hash block is READ from the argon2 crate's default parameters.

/// Memory one argon2 hash holds while it runs (19456 KiB, READ from the crate's
/// default parameters, which `pes_identity::password` uses unchanged).
pub const ARGON2_BLOCK_BYTES: u64 = 19 * 1024 * 1024;

/// Assumed memory where the platform gives no reading. CHOSEN conservative: a
/// small VM, so an unreadable machine is sized as one.
pub const FALLBACK_MEMORY_BYTES: u64 = 1024 * 1024 * 1024;

/// What the process is allowed to use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Machine {
    /// Whole CPUs, rounded up from a fractional quota (0.125 CPU is 1).
    pub cpus: usize,
    /// Bytes of memory.
    pub memory_bytes: u64,
}

/// The values derived from a [`Machine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizing {
    pub workers: usize,
    pub argon2_slots: usize,
    pub blocking_threads: usize,
}

/// Tokio workers. CHOSEN: one per CPU (socket work parallelises, the World
/// tasks are serial), but never more than one per 64 MiB of memory, so a
/// memory-starved box does not spread over threads it cannot feed.
pub fn workers(m: Machine) -> usize {
    let by_memory = (m.memory_bytes / (64 * 1024 * 1024)).max(1) as usize;
    m.cpus.max(1).min(by_memory)
}

/// Concurrent argon2 hashes. CHOSEN: half the CPUs rounded up, so hashing never
/// takes every core from the sockets and the World; at most one eighth of the
/// memory goes to hash blocks (each slot holds a block for the life of the
/// process); at least 1, and never more than the CPUs.
pub fn argon2_slots(m: Machine) -> usize {
    let cpus = m.cpus.max(1);
    let by_cpu = cpus.div_ceil(2);
    let by_memory = (m.memory_bytes / 8 / ARGON2_BLOCK_BYTES).max(1) as usize;
    by_cpu.min(by_memory).clamp(1, cpus)
}

/// Cap on tokio's blocking pool. CHOSEN: one thread per 16 MiB of memory,
/// between 32 and 512 (tokio's own default). 1 GB gives 64, the value measured
/// on the small VM. CPUs do not enter: the pool's threads mostly wait (an
/// argon2 slot, a database call), and a smaller pool only queues work.
pub fn blocking_threads(m: Machine) -> usize {
    ((m.memory_bytes / (16 * 1024 * 1024)) as usize).clamp(32, 512)
}

pub fn derive(m: Machine) -> Sizing {
    Sizing {
        workers: workers(m),
        argon2_slots: argon2_slots(m),
        blocking_threads: blocking_threads(m),
    }
}

/// Detect the machine: the tighter of the cgroup limit and the host's.
pub fn detect() -> Machine {
    let host_cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    let (cpus, memory_bytes) = detect_os(host_cpus);
    Machine {
        cpus: cpus.clamp(1, host_cpus.max(1)),
        memory_bytes: memory_bytes.max(64 * 1024 * 1024),
    }
}

#[cfg(target_os = "linux")]
fn detect_os(host_cpus: usize) -> (usize, u64) {
    let read = |p: &str| std::fs::read_to_string(p).ok();
    let cpu_limit = read("/sys/fs/cgroup/cpu.max")
        .and_then(|s| parse_cpu_max(&s))
        .or_else(|| {
            let quota = read("/sys/fs/cgroup/cpu/cpu.cfs_quota_us")?;
            let period = read("/sys/fs/cgroup/cpu/cpu.cfs_period_us")?;
            parse_cfs(&quota, &period)
        });
    let cpus = cpu_limit.map_or(host_cpus, |c| c.min(host_cpus));
    let host_mem = read("/proc/meminfo")
        .and_then(|s| parse_meminfo(&s))
        .unwrap_or(FALLBACK_MEMORY_BYTES);
    let mem_limit = read("/sys/fs/cgroup/memory.max")
        .and_then(|s| parse_memory_limit(&s))
        .or_else(|| {
            read("/sys/fs/cgroup/memory/memory.limit_in_bytes").and_then(|s| parse_memory_limit(&s))
        });
    (cpus, mem_limit.map_or(host_mem, |m| m.min(host_mem)))
}

/// Windows has no cgroup; `available_parallelism` already honors job-object
/// and affinity limits. Memory is not read (no extra dependency for it), so the
/// conservative fallback applies and the operator's explicit values win.
#[cfg(not(target_os = "linux"))]
fn detect_os(host_cpus: usize) -> (usize, u64) {
    (host_cpus, FALLBACK_MEMORY_BYTES)
}

/// cgroup v2 `cpu.max`: "max 100000" (no limit) or "<quota> <period>".
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_cpu_max(s: &str) -> Option<usize> {
    let mut it = s.split_whitespace();
    let quota = it.next()?;
    let period = it.next().unwrap_or("100000");
    if quota == "max" {
        return None;
    }
    cpus_from(quota.parse().ok()?, period.parse().ok()?)
}

/// cgroup v1 `cpu.cfs_quota_us` (-1 for no limit) and `cpu.cfs_period_us`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_cfs(quota: &str, period: &str) -> Option<usize> {
    let quota: i64 = quota.trim().parse().ok()?;
    if quota <= 0 {
        return None;
    }
    cpus_from(quota as u64, period.trim().parse().ok()?)
}

fn cpus_from(quota: u64, period: u64) -> Option<usize> {
    if quota == 0 || period == 0 {
        return None;
    }
    Some(quota.div_ceil(period).max(1) as usize)
}

/// cgroup v2 `memory.max` ("max" for no limit) or v1 `memory.limit_in_bytes`
/// (a huge page-rounded number for no limit; anything at or above 1 EiB is
/// treated as unlimited).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_memory_limit(s: &str) -> Option<u64> {
    let v: u64 = s.trim().parse().ok()?;
    (v < (1 << 60)).then_some(v)
}

/// `MemTotal` of /proc/meminfo, in bytes.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_meminfo(s: &str) -> Option<u64> {
    let line = s.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;
    fn m(cpus: usize, mem: u64) -> Machine {
        Machine {
            cpus,
            memory_bytes: mem,
        }
    }

    #[test]
    fn one_vcpu_one_gb_matches_the_measured_small_vm() {
        assert_eq!(
            derive(m(1, GIB)),
            Sizing {
                workers: 1,
                argon2_slots: 1,
                blocking_threads: 64
            }
        );
    }

    #[test]
    fn two_cpus_four_gb() {
        assert_eq!(
            derive(m(2, 4 * GIB)),
            Sizing {
                workers: 2,
                argon2_slots: 1,
                blocking_threads: 256
            }
        );
    }

    #[test]
    fn sixteen_cpus_sixty_four_gb() {
        assert_eq!(
            derive(m(16, 64 * GIB)),
            Sizing {
                workers: 16,
                argon2_slots: 8,
                blocking_threads: 512
            }
        );
    }

    #[test]
    fn memory_bounds_the_hash_slots() {
        // 256 MiB: 32 MiB of hash budget holds one block.
        assert_eq!(argon2_slots(m(8, 256 * 1024 * 1024)), 1);
        // 2 GiB, 16 CPUs: 256 MiB budget holds 13 blocks, CPUs allow 8.
        assert_eq!(argon2_slots(m(16, 2 * GIB)), 8);
        // 1 GiB, 16 CPUs: 128 MiB budget holds 6 blocks.
        assert_eq!(argon2_slots(m(16, GIB)), 6);
    }

    #[test]
    fn a_cgroup_smaller_than_the_host_wins() {
        // A 16-core 64 GB host in a 1-CPU 1 GB container sizes as the container.
        let cpus = parse_cpu_max("100000 100000\n").unwrap().min(16);
        let mem = parse_memory_limit("1073741824\n").unwrap().min(64 * GIB);
        assert_eq!(derive(m(cpus, mem)), derive(m(1, GIB)));
    }

    #[test]
    fn cgroup_v2_files() {
        assert_eq!(parse_cpu_max("max 100000\n"), None);
        assert_eq!(parse_cpu_max("200000 100000\n"), Some(2));
        assert_eq!(parse_cpu_max("12500 100000\n"), Some(1));
        assert_eq!(parse_cpu_max("150000 100000"), Some(2));
        assert_eq!(parse_cpu_max("garbage"), None);
        assert_eq!(parse_memory_limit("max\n"), None);
        assert_eq!(parse_memory_limit("536870912\n"), Some(512 * 1024 * 1024));
    }

    #[test]
    fn cgroup_v1_files() {
        assert_eq!(parse_cfs("-1\n", "100000\n"), None);
        assert_eq!(parse_cfs("400000\n", "100000\n"), Some(4));
        assert_eq!(parse_cfs("50000\n", "100000\n"), Some(1));
        assert_eq!(parse_memory_limit("9223372036854771712\n"), None);
        assert_eq!(parse_memory_limit("2147483648\n"), Some(2 * GIB));
    }

    #[test]
    fn meminfo() {
        let s = "MemTotal:       16384000 kB\nMemFree:         100 kB\n";
        assert_eq!(parse_meminfo(s), Some(16384000 * 1024));
        assert_eq!(parse_meminfo("MemFree: 1 kB\n"), None);
    }

    #[test]
    fn detect_returns_usable_numbers() {
        let d = detect();
        assert!(d.cpus >= 1 && d.memory_bytes >= 64 * 1024 * 1024);
    }
}
