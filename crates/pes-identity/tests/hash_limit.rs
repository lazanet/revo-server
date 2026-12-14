//! Many simultaneous logins must not run more than the configured number of
//! argon2 computations at once, and the memory they hold must follow.

use std::time::Duration;

const LIMIT: usize = 2;
const MIB19: u64 = 19 * 1024;

/// Peak resident set of this process in KiB (Linux `VmHWM`), or None elsewhere.
fn hwm_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

#[test]
fn a_burst_of_logins_never_exceeds_the_slot_limit_or_its_memory() {
    pes_identity::password::configure(LIMIT, Some(Duration::from_secs(300)));
    // One hash first so allocator warm-up is not charged to the burst.
    let stored = pes_identity::password::hash("pw");
    pes_identity::password::verify("pw", &stored);
    let before = hwm_kib();

    let threads: Vec<_> = (0..32)
        .map(|_| {
            let stored = stored.clone();
            std::thread::spawn(move || pes_identity::password::verify("pw", &stored))
        })
        .collect();
    for t in threads {
        assert!(t.join().unwrap(), "a queued login waits and then succeeds");
    }

    let peak = pes_identity::password::peak_concurrent();
    assert!(peak <= LIMIT, "{peak} hashes ran at once, limit {LIMIT}");
    if let (Some(before), Some(after)) = (before, hwm_kib()) {
        let grown = after.saturating_sub(before);
        let margin = 16 * 1024;
        assert!(
            grown <= LIMIT as u64 * MIB19 + margin,
            "peak RSS grew {grown} KiB for {LIMIT} slots"
        );
    }
}
