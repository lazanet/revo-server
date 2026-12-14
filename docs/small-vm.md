# Running on a small VM (1 GB, 1 vCPU)

Target: a small cloud VM (1/8 OCPU, 1 GB). Measured with
`docker run --memory=1g --cpus=0.125` on a release build.

## What bounds memory

- **Argon2 hashes** (web login and register, password reset, admin creation,
  and PES 2013's Konami ID login, the only game login that checks a password
  hash; every other title logs in with a bearer token, serial, MD5 digest or
  Steam ticket and never reaches Argon2). READ from `argon2-0.5.3/src/params.rs`:
  the default is 19 MiB (19456 KiB), 2 passes, 1 lane. The parameters are
  unchanged, so existing hashes verify.
- `argon2_slots` (env `PES_ARGON2_SLOTS`): hashes allowed at once. 0 (the
  default) is sized from the machine, CHOSEN: half the CPUs rounded up, at most
  an eighth of memory in 19 MiB blocks, at least 1, never more than the CPUs.
  Extra logins queue in order and wait up to two minutes for a slot
  (`pes_identity::password::VERIFY_WAIT`); they do not fail. Hash blocks live in
  per-slot buffers that are reused, so the hash memory is exactly
  `slots x 19 MiB`, resident for the life of the process.
- `blocking_threads` (env `PES_BLOCKING_THREADS`): bound on tokio's blocking
  pool. 0 is CHOSEN as one thread per 16 MiB of memory, 32 to 512 (64 at 1 GB;
  tokio's own default is 512). Work past it queues.
- `workers` (env `PES_WORKERS`): tokio workers; 0 is one per CPU, at most one
  per 64 MiB of memory.

## Autosizing (`crates/pes-server/src/sizing.rs`)

Detected at startup, the tighter of the cgroup and the host: CPU from cgroup v2
`cpu.max` or v1 `cpu.cfs_quota_us` / `cpu.cfs_period_us` (quota over period,
rounded up), else `available_parallelism`; memory from cgroup v2 `memory.max`
or v1 `memory.limit_in_bytes` (values of 1 EiB or more mean unlimited), else
`/proc/meminfo` `MemTotal`. Windows uses `available_parallelism` and assumes
1 GB. One `sizing:` line at startup shows the result. Config and environment
values still win. Not autosized: `limits.max_connections` (0 already means no
cap, so it cannot also mean auto) and the relay pair caps (bounded by their
port ranges).

### Autosized against hand-set, 2026-10-28

Same release build and account, 200 simultaneous web logins
(`crates/pes-bench`), fresh container per run. Hand-set means the
env overrides at the previously documented values.

| container | sizing | succeeded | p50 | p99 | peak RSS | threads |
|---|---|---|---|---|---|---|
| `--memory=1g --cpus=1` | auto: 1 CPU, 1024 MiB, slots 1, blocking 64 | 200 | 3.14 s | 6.18 s | 38.8 MB | 66 |
| `--memory=1g --cpus=1` | hand-set 1 / 64 / 1 | 200 | 3.12 s | 6.19 s | 39.5 MB | 66 |
| uncapped (16 CPUs, 15 GB) | auto: slots 8, blocking 512 | 200 | 0.58 s | 1.11 s | 180 MB | 217 |
| uncapped | old default: slots 2, blocking 64 | 200 | 1.65 s | 3.35 s | 59.7 MB | 81 |

On the 1 GB / 1 CPU container auto picks exactly the hand-set values. Uncapped,
more slots cut the burst's latency about threefold for 120 MB more memory.

## Blocking-pool deadlock check (READ from the code)

The long-lived blocking users are the durability drain (`durability.rs`, one
thread for the process, ends when its channel closes), the scheduled backup,
the signup-digest mail, the log purge, `steam_verify` and the web and HTTP
gate routes (`spawn_blocking(route)`). None of them blocks on another blocking
task: the drain waits on a channel fed by async code, not on the pool, and the
backup, mail and purge tasks run to completion alone. A route that waits for
an Argon2 slot waits on a slot holder that is itself running (the holder does
only the hash), so the wait always ends. A full pool therefore delays work, it
cannot deadlock it. The cost is that a burst of logins can queue a web page
behind it for the length of the burst.

## Measured (2026-10-22, release build, `--memory=1g --cpus=0.125`)

100 and 300 simultaneous web logins, `crates/pes-bench`. Before is
the previous build: a 5 s slot wait that refused logins, and a fresh 19 MiB
allocation per hash.

| | logins | succeeded | median wait | max wait | peak RSS |
|---|---|---|---|---|---|
| before | 100 | 19 | 5.1 s | 5.3 s | 370 MB |
| after | 100 | 100 | 11.2 s | 22.1 s | 35 MB |
| before | 300 | 21 | 5.6 s | 6.2 s | 417 MB |
| after | 300 | 300 | 33.2 s | 65.9 s | 38 MB |

One hash costs about 0.22 s on this CPU share. The before build's memory came
from each blocking thread's malloc arena keeping its own copy of 19 MiB.

### 1 vCPU, 2026-10-28

Fresh `docker run --memory=1g --memory-swap=1g --cpus=1`, the reference deployment
configuration (every title, `[limits] max_connections_per_ip = 0`), a new
container per run so the burst arrives straight after a start. Web: 200 or 500
clients on a barrier (`crates/pes-bench`). Game: 200 PES 2013 Konami
ID logins from 20 containers of 10, one address each so the per-address limit
does not hide the cost (`crates/pes-bench`), on an account with
no game password yet, which is the only game login that hashes.

| build | burst | succeeded | p50 | p99 | peak RSS |
|---|---|---|---|---|---|
| before | 200 web | 53 (147 dropped) | 2.1 s | 2.2 s | OOM-killed at 1 GB |
| after | 200 web | 200 | 3.0 s | 5.9 s | 42 MB |
| after | 500 web | 500 | 7.6 s | 15.0 s | 41 MB |
| before | 200 game | 200 | 1.2 s | 1.3 s | 216 MB |
| after | 200 game | 200 | 0.6 s | 0.7 s | 38 MB |

Before is the build before the bound (a 5 s slot wait that refused, a fresh
19 MiB per hash kept by each blocking thread's arena). One hash is about 30 ms
at one full core. Threads at peak: 66 (64 blocking, plus the runtime). The
bench builds used `lto = off` and 8 codegen units to fit the build container;
Argon2 is a tight loop and its speed does not depend on it.

## Open risk: client login timeouts

The client-side timeout of PES 2013's Konami ID login request is not recorded
anywhere in `docs/` and has not been read from the client. At 0.22 s per hash
the last of N simultaneous PES 2013 logins waits about `N x 0.22 s`: 22 s at
100, 66 s at 300. If that client gives up sooner than that, the tail of a burst
fails on the client side while the server still computes the hash. The web
panel is unaffected (browsers wait minutes). Nothing short of lowering the
Argon2 cost (which strands existing hashes) or adding session resume would
change this; see STATUS.md.

## Idle wakeups

A burstable VM spends CPU credit on every wakeup, so a process nobody is using
should sleep. Inventory of every periodic timer, READ from the code, with the
period when no player is connected:

| Timer | Where | Period at idle |
|---|---|---|
| World clock (`Command::Tick`: scheduled competition ends, idle-competition sweep, history replay, daily jobs) | `main.rs`, `ops::world_tick_period` | 5 s (was 1 s); 1 s with any connection open |
| Shutdown schedule watcher (admin warnings) | `main.rs` | none until a shutdown is scheduled (was 1 s) |
| Shutdown schedule wait in the main select | `ops::ShutdownSchedule::fired` | none until a shutdown is scheduled (was 1 s) |
| Admin account refresh for in-game `#` commands | `main.rs` | 60 s |
| Sanction expiry and weekly moderation | `main.rs` | 3600 s |
| Scheduled backup | `backup.rs` | `[backup] interval_secs` (3600 in the deployment config) |
| Chat log purge | `main.rs` | `[chat] purge_interval_secs`, default 86400 s |
| Signup digest mail | `main.rs` | 86400 s, only with approval and mail on |
| Monthly season close | `main.rs` | sleeps to the next month, only with `[seasons]` on |
| Durability drain (event log, projector) | `durability.rs` | no timer: blocks on its channel |
| Game relay port (hub tick) | `game_relay/mod.rs` | none without a match; 10 ms per match port while one is relayed |
| PES4 relay idle sweep | `pes-relay` `idle_sweep` | none until the first allocation, then a quarter of the idle timeout (75 s) |
| PES4 relay pool refill | `pes-relay` `pool.rs` | 1 s retry only while no port is free |
| TURN sweep | `pes-turn` | 10 s, only with `[turn]` on (off by default) |
| STUN | `pes-stun` | none; a 250 ms task per probe, only while probing |
| Service-gate providers, live centre | `provider.rs`, `live_centre.rs` | none; checked when a request arrives |

CHOSEN: the World clock's idle period of 5 s. With a player connected the clock
stays at 1 s, since history replay a few seconds after a lobby entry and report
settling depend on it. The period is picked each time the clock fires, so the
first player to connect after a quiet spell can see the first tick up to 5 s
late, which is shorter than the time a client takes from connecting to a lobby.

### Measured (2026-10-22, release build, `--cpus=0.125 --memory=1g`, all 13 titles)

`deploy/revoserver.full.toml` with the web panel, scheduled backups and every
title on, 120 s window starting 20 s after start, counting each thread's
voluntary context switches in `/proc/<pid>/task/*/status` (no `perf` on this
machine; a wakeup from `epoll_wait` or `futex` is one voluntary switch). An
`strace -f` of the baseline showed the three 1 s timers firing at different
phases of each second, which is why they cost about 4 to 5 wakeups a second
between them.

| build | wakeups per second | CPU ticks in the window | RSS |
|---|---|---|---|
| before | 5.99 (main thread 1.00, worker 4.99) | 2 | 14.2 MB |
| after | 0.61 (worker only) | 0 | 16.6 MB |

## Disk writes

What reaches the disk, READ from the code:

- **Event log** (`<database>.events`, `durability.rs`). The drain blocks on its
  channel, so there is no timer. Appends are buffered and fsynced every 32
  records (`SYNC_EVERY`, CHOSEN), and at once for the few events that must not
  be lost (`must_sync`). `Wal::sync` now returns without calling `fsync` when no
  record was appended since the last one (the drain syncs once more at
  shutdown, and compaction syncs first), so an idle server issues no `fsync`.
- **Compaction** (`COMPACT_AT`, 4 MiB, CHOSEN). Past that size, once the
  projector has confirmed every record, the database is checkpointed
  (`wal_checkpoint(FULL)`), the log is rewritten without what the database
  holds, and the directory is synced. That is three fsyncs and about as many
  bytes written as are left in the log, so a few per day on a busy lobby and
  none on a quiet one. Lowering `COMPACT_AT` buys a shorter start-up replay and
  costs more of these; raising it does the reverse.
- **SQLite** is in WAL mode with `synchronous = NORMAL`: commits append to
  `<database>-wal` with no fsync, and only a checkpoint (every 1000 pages, or
  at compaction) syncs.
- **Scheduled backups** (`[backup]`) copy the whole database with
  `VACUUM INTO`, so each one writes `size of the database` bytes and syncs.
  Before this change a backup also ran at every start (tokio's `interval` ticks
  at once) and every tick regardless of writes. Now the first one is an
  interval after start, and a tick takes none when the newest backup is newer
  than the database and its `-wal` (`backup::unchanged_since_last_backup`; it
  errs toward copying). The final backup at a graceful stop follows the same
  rule.

### Measured (2026-10-22, release build, `--cpus=0.125`, empty database, all 13 titles)

`strace -f -e fsync,fdatasync,sync_file_range` on the first 60 s after start,
with `[backup] interval_secs = 3600`:

| build | fsync calls in 60 s | backups written in 60 s |
|---|---|---|
| before | 4 | 1 (299 KB, an empty database) |
| after | 0 | 0 |

### Settings for a free-tier block volume

An Always Free boot volume is a network block device whose IOPS and throughput
scale with its size (INFERRED from the vendor's published volume tiers, not
measured here; check the current figures for the shape). The server's
steady-state write rate is far below even the smallest tier: a handful of small
appends per second under load and no writes idle. The writes worth planning
around are the whole-database copies:

- `interval_secs = 21600` (6 h) and `keep = 8` for a small deployment: two days
  of snapshots. With the skip rule, an idle stretch writes none, so the
  retention window stretches instead of filling with copies of one state. Use
  3600 only when the database is a few MB.
- Size `dir` for `keep x database size`, on the same volume or not; a copy off
  the VM is the real protection (`deploy/README.md`).
- Leave `COMPACT_AT` and `SYNC_EVERY` alone: they are constants, and the
  loss window they imply (up to 31 unsynced non-critical records on a power
  cut) is the existing design.
- `[chat] purge_interval_secs = 86400` deletes in one transaction per day;
  zero rows deleted writes nothing.

## Card catalogues

PES 2017 to PES 2020 myClub cards (`[myclub] pes2017_game_dir` and its
siblings) used to load at start-up, whichever titles ever saw a client. Each is
now a `CardSource` (`pes_era_keyvalue::pes2017_myclub`) that builds on first
use: the first connection to that title's listener starts the load on the
blocking pool, and the first card command waits for it if it is not done. Start-up
checks only that each named directory exists. A database that does not parse
now shows as an error at that title's first client (`the myClub cards did not
load`, naming the key), and the title then serves no cards until restart; it
used to stop the server from starting.

PES 2021's own catalogue (`[myclub] enabled`, `Catalogue` in
`pes2021_myclub_catalogue.rs`) is shared by the 2021 economy and is still built
at start-up.

### Measured (2026-10-22, release build, `--memory=1g`, all 13 titles)

| state | RSS |
|---|---|
| before: all four loaded at start | 33.0 MB (peak 40.7 MB) |
| after: at start | 15.1 MB |
| after a client connects to PES 2017's gate | 23.3 MB |
| after PES 2018, 2019, 2020 as well | 25.2, 32.4, 35.3 MB (peak 47.7 MB) |

A catalogue costs 8 to 10 MB resident, more for the newer titles. The loads
take 0.1 to 0.3 s each at full CPU. With all four titles in use the process
ends 2 MB above the old eager figure, and its peak is higher because loads
overlap with serving; the saving is for a deployment where some titles never
see a client.

## Relay batching

`pes-relay` (the PES4 relay and its pairing service) forwarded each datagram
with one `recvfrom` and one `sendto`. On Linux it now reads up to
`DEFAULT_FORWARD_BATCH` (16, CHOSEN) queued datagrams with one `recvmmsg` and
writes the admitted ones with one `sendmmsg` (`pes_relay::batch`, `Relay::with_batch`;
1 restores the old loop, and so does a kernel or seccomp filter without
`recvmmsg`). Latching, the expected-address rule, rate limiting, ordering and
every counter are the same code path in both (`forward::route`), and
`batched_forwarding_delivers_the_same_datagrams_in_order_with_the_same_counters`
runs one script through both and compares the counters. Other platforms keep
the per-datagram loop.

Not batched: the `pes-server` game relay (`game_relay/mod.rs`), which carries
PES 2017 to PES 2021 matches. Its terminating mode runs each datagram through
per-link crypto and state (`hub.rs`) and its forward mode reads into 64 KiB
buffers, so batching it changes more than the system calls and needs its own
measurement. Its 10 ms timer tick runs only while a match is relayed.

### Measured (2026-10-22, release build, relay under `docker run --cpus=0.125`, generator in a second container on the host network)

One pair, 100-byte datagrams flat out from the joiner, rate limit lifted, 12 s
windows, three runs each interleaved (`crates/pes-relay/examples/relay_bench.rs`,
`docs/load-testing.md`).

| forwarding | packets per second (range) | packets per CPU second |
|---|---|---|
| one datagram per call | 28.9k (28.3k to 29.4k) | 227k |
| batch of 16 | 35.6k (31.8k to 37.4k) | 275k |

About 20% more throughput on the same quota. A real match sends tens of
datagrams a second per direction, so this matters for how many matches one
vCPU can carry and not for any single match. The ranges overlap on the low
batched run, which hit a long poll gap in the harness (the window ran 15 s); a
longer series would tighten it.

## Load-test swarm

`swarm --workload lobby` (`crates/pes-bench/src/lobby.rs`) holds players in a
lobby with chat fan-out for PES6 and PES 2013; see `docs/load-testing.md` for
what it sends and `crates/pes-bench` for the run under
`--cpus=0.125 --memory=1g`. Both titles log in, enter the lobby and chat on a
real release server (20 players each, all chat lines delivered to all 20 at
about 1 ms). PES 2017 and PES 2021 framing is still not offered.

### Capacity at `--cpus=0.125 --memory=1g` (2026-10-22)

Release server, one title configured with one lobby of 2000 seats, a chat line
per player every 10 s, 30 s window after the ramp and 5 s warm-up, swarm on the
host (`crates/pes-bench`). Deliveries per second is chat lines times
players in the lobby. CPU is the server's share of one core over the window
(the quota is 0.125); the ramp before the window is not in it. Memory is the
container's after the run. "Entered" is players that finished login and joined
the lobby within the 20 s each step is given; "dropped" is players the server
closed after they entered.

#### What was wrong with PES 2013 (OBSERVED unless marked)

The first measurement of this section blamed entry cost and left the cause
unisolated. Measured, there were four separate things, two of them silent
failures that had nothing to do with CPU.

1. **The server closed connections with no log line.** A connection's output in
   one runtime turn is capped at 64 KiB (`Outbox::DEFAULT_CAPACITY`); past it the
   connection is closed as not reading, and that close logged nothing. PES 2013
   sends every occupant the whole lobby list on every arrival (`list_type="ADD"`,
   the client replaces its store with each push, READ from `pes2013_lists.rs`),
   about 110 bytes a player, and a turn that is behind folds several arrivals
   into one. At 200 players that is 22 KB a push, three pushes to the cap.
   INFERRED mechanism: the only silent close path in `Runtime::absorb` is this
   one, and mid-run drops arrived with no `writer stalled` line; OBSERVED effect:
   with the cap raised to 2 MiB for key-value titles, players in the lobby at the
   window start went from 79 to 112 (before) to 179 of 200. It is logged now
   (`outbox over its cap, dropping connection`).
2. **The World starved the writers.** On a one-worker runtime the World task
   keeps taking turns while its input is backed up (tokio yields it only after
   128 ready operations). Each turn queues a buffer to every connection's
   writer, whose queue is 32 deep, and no writer runs in between. When the queue
   fills, `flush` closes the connection, and it closes all of them at once:
   186 of 200 `writer stalled` lines inside two seconds, then a lobby of 14. The
   World now yields after any turn that flushed. This was not specific to PES
   2013: PES6 lost 250 to 480 of 600 players before and held 800 after (the
   mechanism for PES6 is INFERRED from the before/after, not logged).
3. **Per-recipient work in a notice that is identical for every recipient.**
   Sampling the worker thread with gdb (a release build with line tables, the
   server under gdb with `PR_SET_CHILD_SUBREAPER`, 90 samples taken during a
   ramp) showed Blowfish key expansion in 13 of 45 busy samples (a cipher was
   built per rendered reply), then `KvMessage::to_payload` allocating a `String`
   and calling `fmt` per record (22 of 57 samples under `absorb`), then Blowfish
   itself. Fixed without changing a byte: one process-wide cipher; per-position
   block memo (ECB, so a block equal to the same block of the previous reply
   reuses its ciphertext, and a lobby push differs between recipients only in
   the request number); `to_payload` writes into one buffer. Worker-thread CPU
   ticks over the same 200-player run: 510 to 597 before (two runs), 421 with the
   first two, 385 with all three, so about a third.
4. **The load generator was spending as much as the server.** The swarm decrypted
   and parsed every list push. During a ramp it used 1.6 cores of a host that
   was also running other work. It now skips split frames in the lobby loop. With
   the old behavior removed but the server unchanged, 200 players still lost 105,
   so the generator was a contributor and not the cause.

Not causes: the per-IP and connection limits (the script lifts both to 20000),
disk (a tmpfs database changed nothing: 131 of 200 dropped, as on disk), and the
Argon2 slots (PES 2013 logs in by name here, no hash).

What remains is inherent to the wire behavior and cannot be changed without
changing what a PES 2013 client receives: the whole lobby list goes to every
occupant on every arrival, so the bytes a lobby entry costs grow with the square
of the lobby and the total for a lobby grows with the cube. Capacity is now set
by CPU, and past it players fail to finish entering instead of being dropped.

PES6 (20 logins per second), before the fixes:

| players | held at end | dropped | deliveries/s | chat p50 / p99 | login to lobby p50 | CPU (cores) | RSS |
|---|---|---|---|---|---|---|---|
| 100 | 100 | 0 | 1.0k | 0.9 / 1.5 ms | 1.1 ms | 0.01 | 19 MB |
| 300 | 300 | 0 | 9.0k | 2.2 / 6.8 ms | 1.7 ms | 0.07 | 25 MB |
| 400 | 400 | 0 | 16.0k | 3.0 / 28.3 ms | 2.2 ms | 0.11 | 28 MB |
| 600 | 118 to 351 | 249 to 482 | 12k to 1.4k | 1.0 to 2.7 / 2.3 to 53 ms | 3.7 to 4.6 ms | 0.01 to 0.09 | 34 to 42 MB |

PES6 after:

| players | held at end | dropped | deliveries/s | chat p50 | CPU (cores) | RSS |
|---|---|---|---|---|---|---|
| 400 | 400 | 0 | 15.1k | 5.1 ms | 0.12 | 27 MB |
| 600 | 600 | 0 | 35.6k | not in window | 0.13 | 28 MB |
| 800 | 800 | 0 | 62.7k | not in window | 0.13 | 40 MB |
| 1000 | 936 | 64 | 86.0k | not in window | 0.13 | 58 MB |

At 400 the figure is the same as before because that run is limited by the chat
rate (a line per player every 10 s), not by the server; the difference shows at
600 and above. One run each, so the 1000 row is a ceiling estimate. "Not in
window" means the chat histogram had no samples inside the 30 s window because
the server was behind; the swarm prints null then.

PES 2013 before the fixes (5 logins per second; at 20 per second 100 players
already lost three and 300 lost 212):

| players | held at end | dropped | deliveries/s | chat p50 / p99 | login to lobby p50 | CPU (cores) | RSS |
|---|---|---|---|---|---|---|---|
| 50 | 50 | 0 | 250 | 2.7 / 3.7 ms | 5.0 ms | 0.01 | 20 MB |
| 100 | 100 | 0 | 1.0k | 5.0 / 49.9 ms | 10.1 ms | 0.05 | 25 MB |
| 200 | 20 | 180 | 65 | none | none | 0.04 | 38 MB |

PES 2013 after:

| players asked | ramp/s | entered | dropped | failed to enter | deliveries/s | chat p50 | CPU (cores) | RSS |
|---|---|---|---|---|---|---|---|---|
| 50 | 5 | 50 | 0 | 0 | 250 | 0.9 ms | 0.00 | 19 MB |
| 100 | 5 | 100 | 0 | 0 | 1.0k | 1.4 ms | 0.01 | 23 MB |
| 200 | 5 | 200 | 0 | 0 | 3.9k | 3.7 ms | 0.08 | 73 MB |
| 250 | 5 | 231 | 0 | 0 | 2.5k | not in window | 0.13 | 109 MB |
| 300 | 5 | 243 | 0 | 0 | 3.7k | not in window | 0.13 | 119 MB |
| 400 | 5 | 242 | 0 | 135 | 1.5k | not in window | 0.13 | 164 MB |
| 200 | 20 | 168 | 0 | 32 | 2.5k | not in window | 0.13 | 103 MB |
| 300 | 20 | 175 | 0 | 99 | 1.4k | not in window | 0.13 | 141 MB |

PES 2013 now holds 200 with the CPU quota to spare and saturates between 200 and
250. Past that nobody is dropped, and the entry rate is the quota: about 230
players inside after the ramp, whatever number were asked for. Entering faster
is worse (20 a second gets 170 in where 5 gets 240) because the pushes for the
players already inside are built per arrival, so a burst of arrivals multiplies
the list traffic. A real deployment on this shape should expect a few hundred
PES 2013 players in one lobby at most, and ramps of a few logins a second. RSS
grows with the square of the lobby (each connection keeps its own copy of the
lobby list for the list watch, `ClientView::users`): 164 MB at 242 players. The
1 GB limit is not near, but at that growth a 600-player lobby would be.  (Superseded by the section below: the lists are shared now.)

Cap `max_connections` and lobby `capacity` for PES 2013 by the CPU figure
(about 200) and not by memory.

#### The lobby list rendered once per change (2026-10-23)

Per arrival the server built the lobby list, copied it into a message,
stamped, split and encrypted it, once for every occupant; and every connection
kept its own copy of the list (`ClientView::users`). The measurements above
were taken with a swarm whose players did not arm the list watch, so each
player's list began at its own arrival; it now does (OBSERVED for a retail
client), and the lists are the same for everyone.

What is shared now: a connection's list is an `Arc`, and the result of one
arrival or departure applied to a given list is computed once and handed to
every connection holding that list; a list sent whole joins an equal list that
is already held. The rendered `CMD_REQWATCHL_BLOCKPLAYERLIST` message is cached
per list, and the service caches its split, encrypted frames per list and
request number (`SharedRender`, `ContextService::encode_shared`). Per
recipient there remains the packet header, counter, digest and obfuscation,
which the outbox adds and which depend on the connection's packet counter, so
the bytes on each connection are what they were
(`tests/lobby_list_sharing.rs` compares a split list for recipients with
different request numbers with the per-recipient path, frame by frame). Not
shared: the room list (still per connection, from each view's rooms), a
lobby with the debug phantom player planted, and PES 2010.

Same server before and after, the swarm with the list watch, `RAMP=5`:

| players asked | before: entered / CPU / RSS | after: entered / CPU / RSS |
|---|---|---|
| 200 | 198 / 0.13 / 142 MB | 200 / 0.05 / 37 MB |
| 250 | 194 / 0.13 / 158 MB | 250 / 0.08 / 91 MB |
| 300 | 208 / 0.13 / 147 MB | 300 / 0.12 / 151 MB |
| 400 | 217 / 0.13 / 230 MB | 357 / 0.13 / 337 MB |

Nobody was dropped in either column. The CPU quota is now reached near 300
players, and at 400 the entry rate is still the quota. The RSS at 300 and 400
is pushes queued per connection behind a server that is at its quota (each
connection may buffer up to 2 MiB in a turn), not retained lists; at 200 and
250, where the server keeps up, it is 37 and 91 MB.

PES6 (a lobby push there is one occupant, not the list) is unchanged by this
and was re-run for the record at 20 logins a second:

| players | before: held / dropped / CPU / RSS | after: held / dropped / CPU / RSS |
|---|---|---|
| 800 | 800 / 0 / 0.13 / 40 MB | 748 / 52 / 0.13 / 42 MB |
| 1000 | 980 / 20 / 0.13 / 59 MB | 926 / 72 / 0.13 / 57 MB |

The PES6 server code is identical in both runs; the difference is run to run at
the quota and not a change. PES6's ceiling is somewhere near 800 to 900.
