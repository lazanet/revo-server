# External identity, PES5 support, and scaling up

Answers to three design questions raised during phase 0, with the decisions already
applied to the tree where they were cheap to make now and expensive to retrofit.

---

## 1. Connecting to an SMF forum

### The constraint

Phase 0 established how authentication actually works, and it rules out the obvious
approach. The login handler reads a 16-byte value from the **ciphertext** of the
Blowfish-encrypted 0x3003 payload, hex-encodes it to 32 characters, and looks it up in
the `users` table by equality. There is no password comparison anywhere in the flow.
Registration stores that same ciphertext, so the value functions as a bearer token.

The consequence is that **the game server never sees a password and therefore cannot
verify one against SMF.** SMF stores `sha1(strtolower(username) . password)` in the 2.0
line and bcrypt in 2.1. Neither can be derived from what the client sends, and the
client cannot be made to send anything else.

Pass-through authentication against `smf_members.passwd` is not possible. That is a
property of the game protocol, not a limitation of the design.

### The model that does work

Treat SMF as the **identity provider** and the game credential as something SMF
**provisions**:

1. A person authenticates to SMF normally.
2. A provisioning page, running inside SMF, lets them set or reset their game
   credential.
3. That page calls our HTTP API, which stores the derived token alongside a link row
   mapping the SMF member ID to our account.
4. The game server continues to do nothing but token lookup, exactly as it does today.

Three options for step 2, in increasing order of robustness:

| Approach | How | Trade-off |
|---|---|---|
| Read `smf_members` and verify the password directly | Implement SMF's hashing per version | Works, but duplicates SMF's auth logic and breaks on their upgrades |
| Validate the SMF session cookie | Parse the cookie, check against `smf_members` | Avoids handling passwords, still couples to their schema |
| **A page inside SMF (recommended)** | A small mod or custom action where SMF has already authenticated the user, calling our API with a shared secret | No duplication of SMF auth, survives SMF upgrades, and is the only option that stays correct if they change hashing again |

The third option is the one to build. It also generalizes: the same API accepts a
Discord OAuth callback or any other provider without the game server learning about it.

### How this lands in the codebase

The plan currently bundles credential lookup into `Storage`. Split it, because identity
and statistics have genuinely different lifetimes, failure modes, and backends:

```rust
/// Resolves a game credential to an account. Called once per login, from the
/// connection task, never from the World.
#[async_trait]
pub trait IdentityProvider: Send + Sync + 'static {
    async fn resolve(&self, token: &UserToken) -> Result<Option<Account>>;
}

pub struct Account {
    pub id: UserId,
    /// Provider-scoped identifier, such as an SMF member ID.
    pub external_id: Option<String>,
    pub display_name: String,
    pub status: AccountStatus, // Active, Banned { until, reason }, Suspended
}
```

Implementations: `LocalIdentity` against our own table, and `SmfIdentity` joining the link table to `smf_members` so
forum bans and group membership can gate access.

Two operational rules for the SMF backend:

- **Cache resolutions with a TTL.** A forum database hiccup must not block logins. Serve
  a cached result and log the failure.
- **Fail closed on bans, open on lookups.** An unreachable forum should let known-good
  cached accounts in, but a positive ban result must be honored immediately.

### Writing results back

This needs no new mechanism. Match results already flow out of the World as `Event`
values, so an SMF integration is either a `Storage` backend writing to its own tables
alongside SMF, or a `Hook` subscriber posting to the forum. Both already exist in the
design and both sit off the hot path.

Writing directly into SMF's own tables is possible but not recommended. Use separate
tables joined by member ID, so a forum upgrade cannot corrupt game data and vice versa.

### Two security notes

**The token is a secret equivalent to a password.** Anyone who obtains it can log in as
that user, and there is no second factor. It must never appear in logs, and the
provisioning page must support regeneration. The schema carries a
`reset_nonce` column for that purpose.

**Token entropy is bounded by whatever the credential derives from.** The Blowfish key
is a published constant, so a weak input is brute-forceable offline by anyone who
captures a login packet. The provisioning page should enforce a minimum credential
strength. This is inherited from the protocol and cannot be fixed server-side.

### One open question for the phase 0 corpus

The exact inputs the client hashes to produce those 16 bytes are not yet confirmed. A
registration flow collects a username, a password, and a 20-character serial,
and computes an MD5 in browser JavaScript, but which fields feed the in-game derivation
has not been verified. Capturing a real login is what settles it.

The recommendation above holds under any answer, because SMF authenticates the person
and the provisioning page sets whatever the game expects. The detail only affects the
provisioning form's fields.

## 2. PES5 support

Yes, and it is inexpensive.

**The framing is shared** between both generations. Header layout, MD5 placement, and the XOR are identical. The codec built in
phase 0 already handles both.

That was worth acting on immediately, so two changes are already in the tree:

- `pes6-proto` is now **`pes-proto`** and `pes6-proxy` is **`pes-proxy`**. The names were
  wrong, and renaming after handlers accumulate would be far more disruptive.
- A **`Variant`** enum covering `Pes5`, `We9`, `We9Le`, `Pes6`, and `We2007`, with
  `supports_2v2()` and `has_rating()` predicates and a mapping from login port.

**What actually differs** is the handler set and some body layouts. PES6 adds 2v2,
ratings, and a different room and match packet set.

**Do not express this as inheritance**, with PES6 overriding PES5 selectively:
it makes the actual differences between the two games invisible in the
source. Use explicit dispatch instead:

```rust
pub struct HandlerTable {
    handlers: HashMap<u16, Handler>,
}

impl HandlerTable {
    fn common() -> Self { /* handlers both generations share */ }
    pub fn for_variant(v: Variant) -> Self {
        let mut t = Self::common();
        match v {
            Variant::Pes6 | Variant::We2007 => t.extend(pes6_handlers()),
            _ => t.extend(pes5_handlers()),
        }
        t
    }
}
```

This makes every divergence a visible entry in a table rather than an implicit override,
which matters when the reason for a divergence is "the client hangs otherwise."

**Recommendation:** build PES6 to completion first. It is the larger community and the
harder of the two, so PES5 becomes largely additive afterward. The seams are in place,
so no PES5 work is required now, and none is foreclosed.

## 3. Running on much faster hardware

The useful question is which Raspberry Pi decisions become liabilities at scale. Most do
not.

| Decision | On fast hardware |
|---|---|
| Write coalescing | Still correct. Fewer syscalls and segments helps at any size. |
| Slab allocation and pooled buffers | Still correct. Lower cache pressure. |
| Bounded outbox with disconnect on overflow | Still correct, and more important with more clients. |
| Synchronous World with no I/O | Still correct, and the basis of replay testing. |
| **`current_thread` runtime** | **The one real liability.** Caps throughput at one core. |

So the answer is not that the design needs rework. It needs one property preserved from
the start: **the World must be shard-scoped rather than a global singleton.**

### Shard by lobby

Lobbies are almost perfectly independent. Chat, rooms, matches, presence, and player
lists are all lobby-scoped. Cross-lobby interaction is rare and read-mostly: the lobby
list, friends, and global player search.

That makes lobbies the natural shard key:

- N shards, each owning a disjoint set of lobbies, each on its own thread with its own
  `current_thread` runtime.
- A connection binds to the shard owning its current lobby. Changing lobbies migrates
  the session, which is rare and cheap.
- Cross-shard reads go through a read-mostly directory, published as an atomically
  swapped snapshot refreshed on an interval, serving the global player index.
- Each shard keeps its own event log. The WAL and projector merge them using per-shard
  sequence numbers.

This scales close to linearly with lobby count and preserves single-writer determinism
**per shard**, so replay testing keeps working unchanged. That last property is why
sharding by lobby beats a work-stealing thread pool over shared state: a shared-state
design would trade away the deterministic replay that the corpus-driven test strategy
depends on.

### What else changes at scale

- **The MD5 floor stops mattering.** x86 hashes far faster than ARM1176, and an assembly
  or SIMD implementation is available if it ever shows up in a profile.
- **`writev` becomes worthwhile.** At Raspberry Pi packet sizes the memcpy wins; with
  more traffic and larger bursts, the iovec bookkeeping pays for itself.
- **`SO_REUSEPORT` with per-shard accept loops** removes the single accept path, provided
  connections belonging to one player land on the same shard. Shard by source address, or
  accept centrally and hand off.
- **Fan-out is still the limit.** It is the limit on every hardware target. Sharding by
  lobby is the fix, which is the same conclusion reached from the opposite direction.

### What to do now

Build none of it. Preserve one invariant instead: **no global singletons in the World
layer, and all cross-lobby lookups behind a trait.** That keeps sharding a
configuration change rather than a rewrite.

Concretely, when phase 1 starts:

- `World::new()` takes the set of lobbies it owns rather than assuming it owns all of
  them.
- Cross-lobby queries go through a `Directory` trait, implemented in-process at first.
- The event log carries a shard ID from the beginning, even while there is only one.

Those three constraints cost nothing today and are the entire difference between
scaling by configuration and scaling by rewrite.

### Honest limits

Sharding helps when load spreads across many lobbies. It does not help a single
enormous lobby, because that lobby is one shard by definition. The mitigation is the
same per-lobby player cap the plan already relies on. Quote capacity with the lobby
count and cap stated, not as a single player number.
