//! Hashing for the web account password.
//!
//! Separate from [`crate::credential::Credential`], which carries what a *game*
//! sends: a bearer token, a Konami ID digest, a Steam ticket. None of those are
//! passwords and none of them are hashed here. This is only for the password a
//! player types into the web panel, which is why it is the one secret in this
//! project that is not compared byte for byte.

use argon2::password_hash::{Output, ParamsString, PasswordHash, SaltString};
use argon2::{Algorithm, Argon2, Block, Params, Version};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Hash `password` for storage, as a self-describing PHC string.
///
/// The string carries the algorithm, version and parameters alongside the salt
/// and hash, so a future change to the work factor does not strand accounts
/// hashed under the old one: [`verify`] reads the parameters back out of the
/// string rather than assuming today's.
pub fn hash(password: &str) -> String {
    let _slot = SLOTS
        .acquire(None)
        .expect("an unbounded wait always ends with a slot");
    let salt = SaltString::generate(&mut rand_core_compat::OsRng);
    // The default parameters are the crate's recommended ones. Nothing about
    // this deployment justifies a different work factor, and a custom one
    // chosen without measurement is as likely to be wrong as the default.
    let params = Params::default();
    let mut raw_salt = [0u8; 64];
    let raw_salt = salt
        .as_salt()
        .decode_b64(&mut raw_salt)
        .expect("a generated salt decodes");
    let mut out = [0u8; Params::DEFAULT_OUTPUT_LEN];
    SLOTS
        .compute(
            &params,
            Algorithm::default(),
            Version::default(),
            password.as_bytes(),
            raw_salt,
            &mut out,
        )
        .expect("hashing a bounded password with a fresh salt does not fail");
    PasswordHash {
        algorithm: Algorithm::default().ident(),
        version: Some(Version::default().into()),
        params: ParamsString::try_from(&params).expect("default parameters encode"),
        salt: Some(salt.as_salt()),
        hash: Some(Output::new(&out).expect("a 32 byte output is valid")),
    }
    .to_string()
}

/// Check `password` against a hash produced by [`hash`].
///
/// A hash that does not parse (corrupt storage, or a row from before this
/// column existed) is treated as a non-match rather than a panic: a login
/// attempt is not the place to crash a connection task.
///
/// Waits up to the configured wait (default [`VERIFY_WAIT`]) for one of the
/// process's argon2 slots and only then refuses the login, so a burst queues
/// and is served in turn, and an attempt nobody can still be waiting for
/// releases its thread.
pub fn verify(password: &str, stored_hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(stored_hash) else {
        tracing::warn!("a stored password hash did not parse; refusing the login");
        return false;
    };
    // The parameters come from the stored string, as `PasswordVerifier` does,
    // so hashes made under other work factors still verify.
    let (Some(salt), Some(expected)) = (parsed.salt, parsed.hash) else {
        return false;
    };
    let Ok(algorithm) = Algorithm::try_from(parsed.algorithm) else {
        return false;
    };
    let Ok(version) = parsed.version.map(Version::try_from).transpose() else {
        return false;
    };
    let Ok(params) = Params::try_from(&parsed) else {
        return false;
    };
    let mut raw_salt = [0u8; 64];
    let Ok(raw_salt) = salt.decode_b64(&mut raw_salt) else {
        return false;
    };
    let Some(_slot) = SLOTS.acquire(Some(*SLOTS.wait.get_or_init(|| VERIFY_WAIT))) else {
        tracing::warn!("every argon2 slot stayed busy past the wait; refusing the login");
        return false;
    };
    let mut out = vec![0u8; expected.len()];
    if SLOTS
        .compute(
            &params,
            algorithm,
            version.unwrap_or_default(),
            password.as_bytes(),
            raw_salt,
            &mut out,
        )
        .is_err()
    {
        return false;
    }
    // `Output`'s equality is constant time.
    Output::new(&out).is_ok_and(|computed| computed == expected)
}

/// How long a verification waits for a slot before refusing. **Chosen**: two
/// minutes. A queued login must wait, not fail, and a player whose client has
/// given up (see `docs/small-vm.md` for the numbers) is no longer listening, so
/// this only exists to release the blocking thread of an attempt nobody is
/// waiting for, in a flood that outlasts every client timeout.
pub const VERIFY_WAIT: Duration = Duration::from_secs(120);

/// Argon2 computations allowed at once in this process. **Chosen**: half the
/// cores, at least one and at most two. One default-parameter hash holds 19 MiB
/// (**READ** from `argon2-0.5.3/src/params.rs`: `DEFAULT_M_COST` is 19 * 1024
/// KiB, `DEFAULT_T_COST` 2, `DEFAULT_P_COST` 1) and one core for its whole run,
/// so a bound on concurrency is a bound on memory and on how much of the
/// machine logins can take from the game ports. A hash is single-threaded
/// (`p_cost` 1), so a second slot only buys throughput on a second core, and
/// half the cores leaves the rest to the sockets and the `World` tasks. On the
/// 1 vCPU target this is one slot, 19 MiB; at the cap it is two, 38 MiB.
/// [`configure`] overrides it.
pub fn default_slots() -> usize {
    (std::thread::available_parallelism().map_or(1, |n| n.get()) / 2).clamp(1, 2)
}

/// Set the process-wide limits. `slots` of zero means [`default_slots`]. Only
/// the first call (or the first hash, which fixes the defaults) takes effect,
/// so call it once at startup before anything logs in.
pub fn configure(slots: usize, wait: Option<Duration>) {
    let _ = SLOTS
        .limit
        .set(if slots == 0 { default_slots() } else { slots });
    if let Some(wait) = wait {
        let _ = SLOTS.wait.set(wait);
    }
}

/// Argon2 computations allowed at once in this process.
pub fn max_concurrent() -> usize {
    SLOTS.limit()
}

/// The most computations that ever ran at once since startup, for tests and
/// for `/status`-style reporting.
pub fn peak_concurrent() -> usize {
    SLOTS.peak.load(std::sync::atomic::Ordering::Relaxed)
}

static SLOTS: Slots = Slots::new();

/// A counting semaphore for blocking callers. Every caller of [`hash`] and
/// [`verify`] is already off the async runtime's workers, or must be, so a
/// blocking wait is the right primitive.
struct Slots {
    held: Mutex<usize>,
    freed: Condvar,
    limit: OnceLock<usize>,
    wait: OnceLock<Duration>,
    peak: std::sync::atomic::AtomicUsize,
    buffers: Mutex<Vec<Vec<Block>>>,
}

struct Slot<'a>(&'a Slots);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        *self.0.held.lock().unwrap_or_else(|p| p.into_inner()) -= 1;
        self.0.freed.notify_one();
    }
}

impl Slots {
    const fn new() -> Self {
        Self {
            held: Mutex::new(0),
            freed: Condvar::new(),
            limit: OnceLock::new(),
            wait: OnceLock::new(),
            peak: std::sync::atomic::AtomicUsize::new(0),
            buffers: Mutex::new(Vec::new()),
        }
    }

    #[cfg(test)]
    fn with_limit(limit: usize) -> Self {
        let slots = Self::new();
        slots.limit.set(limit).expect("fresh");
        slots
    }

    /// Run one computation in a block buffer that outlives it. The caller holds
    /// a slot, so at most [`Self::limit`] buffers exist. Letting the crate
    /// allocate 19 MiB per call instead leaves a copy behind in every thread's
    /// malloc arena, which on a pool of dozens of blocking threads is
    /// hundreds of MiB of resident memory that no hash is using
    /// (**OBSERVED**: 32 threads, 2 slots, 623 MB peak growth).
    fn compute(
        &self,
        params: &Params,
        algorithm: Algorithm,
        version: Version,
        password: &[u8],
        salt: &[u8],
        out: &mut [u8],
    ) -> argon2::Result<()> {
        let mut blocks = self
            .buffers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pop()
            .unwrap_or_default();
        blocks.resize(params.block_count(), Block::default());
        let result = Argon2::new(algorithm, version, params.clone())
            .hash_password_into_with_memory(password, salt, out, &mut blocks);
        self.buffers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(blocks);
        result
    }

    fn limit(&self) -> usize {
        *self.limit.get_or_init(default_slots)
    }

    /// A slot, waiting up to `wait` (for ever when `None`) for one to free.
    fn acquire(&self, wait: Option<Duration>) -> Option<Slot<'_>> {
        let limit = self.limit();
        let deadline = wait.map(|w| Instant::now() + w);
        let mut held = self.held.lock().unwrap_or_else(|p| p.into_inner());
        while *held >= limit {
            held = match deadline {
                None => self.freed.wait(held).unwrap_or_else(|p| p.into_inner()),
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return None;
                    }
                    self.freed
                        .wait_timeout(held, left)
                        .unwrap_or_else(|p| p.into_inner())
                        .0
                }
            };
        }
        *held += 1;
        self.peak
            .fetch_max(*held, std::sync::atomic::Ordering::Relaxed);
        Some(Slot(self))
    }
}

/// `argon2`'s `password-hash` re-exports `rand_core` at whatever version it
/// depends on, and `SaltString::generate` wants its `CryptoRngCore`. Naming it
/// through this alias means an upstream bump only has to be fixed in one place.
mod rand_core_compat {
    pub use password_hash::rand_core::OsRng;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_verifies_against_its_own_hash() {
        let hashed = hash("correct horse battery staple");
        assert!(verify("correct horse battery staple", &hashed));
    }

    #[test]
    fn hashes_interoperate_with_the_crates_own_allocating_path() {
        use argon2::password_hash::{PasswordHasher, PasswordVerifier};
        let ours = hash("pw one");
        let parsed = PasswordHash::new(&ours).unwrap();
        assert!(Argon2::default()
            .verify_password(b"pw one", &parsed)
            .is_ok());
        assert!(Argon2::default()
            .verify_password(b"pw two", &parsed)
            .is_err());
        let salt = SaltString::generate(&mut rand_core_compat::OsRng);
        let theirs = Argon2::default()
            .hash_password(b"pw one", &salt)
            .unwrap()
            .to_string();
        assert!(verify("pw one", &theirs));
        assert!(!verify("pw two", &theirs));
    }

    #[test]
    fn the_wrong_password_is_refused() {
        let hashed = hash("correct horse battery staple");
        assert!(!verify("wrong", &hashed));
    }

    #[test]
    fn two_hashes_of_the_same_password_differ() {
        // Salted, so storing the same password twice does not leak that they
        // match by equal ciphertext.
        assert_ne!(hash("hunter2"), hash("hunter2"));
    }

    #[test]
    fn slots_bound_concurrency_and_a_bounded_wait_gives_up() {
        let slots = Slots::with_limit(2);
        let a = slots.acquire(None).unwrap();
        let _b = slots.acquire(None).unwrap();
        let started = Instant::now();
        assert!(
            slots.acquire(Some(Duration::from_millis(100))).is_none(),
            "a third is refused"
        );
        assert!(started.elapsed() >= Duration::from_millis(100));
        drop(a);
        assert!(
            slots.acquire(Some(Duration::ZERO)).is_some(),
            "a released slot is reusable"
        );
    }

    #[test]
    fn a_waiter_gets_the_slot_that_frees() {
        let slots = std::sync::Arc::new(Slots::with_limit(1));
        let held = slots.acquire(None).unwrap();
        let waiter = {
            let slots = std::sync::Arc::clone(&slots);
            std::thread::spawn(move || slots.acquire(Some(Duration::from_secs(5))).is_some())
        };
        std::thread::sleep(Duration::from_millis(50));
        drop(held);
        assert!(waiter.join().unwrap());
    }

    #[test]
    fn the_default_limit_is_at_least_one_and_at_most_two() {
        assert!((1..=2).contains(&default_slots()));
    }

    /// The 1 GB budget (`docs/small-vm.md`) assumes 19 MiB a hash, and the
    /// work factor must not be lowered to fit it.
    #[test]
    fn the_work_factor_is_the_crates_default_and_a_hash_records_it() {
        let params = Params::default();
        assert_eq!(
            (params.m_cost(), params.t_cost(), params.p_cost()),
            (19 * 1024, 2, 1)
        );
        assert!(hash("x").contains("$m=19456,t=2,p=1$"));
    }

    #[test]
    fn a_corrupt_hash_is_a_refusal_not_a_panic() {
        assert!(!verify("anything", "not a phc string"));
    }
}
