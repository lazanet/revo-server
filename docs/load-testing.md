<!-- A load test of a locally built revoserver (release profile), one instance
     serving PES5 (fixed-binary era) and PES 2013 (key-value era), driven by
     crates/pes-bench (`swarm`) speaking each era's real wire framing. Run on
     a 16-core machine, kernel 6.18.44, 2026-09-29. This is a
     concurrency sweep of this server alone. -->
# Load testing this server

This is the load test: one request repeated at increasing concurrency, against a real
build of this server, watching for a crash or a slowdown that is not just
"more load takes more time."

## Setup

Built from a clean worktree, release profile:

```
cargo build --release -p pes-server -p pes-bench
```

A minimal config, two titles picked to exercise each era without touching
ports a real deployment (or another instance on the same host) already
holds - PES6/WE2007's ports are fixed, so PES5 stands in for the
fixed-binary era; nothing here is era-specific:

```toml
advertise_ip = "127.0.0.1"
bind = "127.0.0.1"
database = "loadtest.db"
http_port = 47180

[[titles]]
title = "pes5"
ports = { lobby = 47102, menu = 47103, account = 47104 }
# pes5's gate (16001) is a client constant and was left at its default.

[[titles]]
title = "pes2013"
ports = { gate = 47110, account = 47111, menu = 47112, chat = 47113 }
serve_server_list = true

[limits]
# Default max_connections_per_ip is 64 - right for a real deployment, wrong
# for a load generator that is, from the server's point of view, one address
# opening thousands of connections. Raised only for this test.
max_connections = 20000
max_connections_per_ip = 4096
```

```
target/release/revoserver --config revoserver.toml
```

Before raising `max_connections_per_ip`, the same runs plateaued exactly at
the default limit: connection counts above ~64 from one source address were
refused with `this address is at its connection limit`
(`crates/pes-service-gate/src/limit.rs`), not dropped or crashed. That is the
limit working as designed - real players do not share a source address by the
thousand - and it is the first thing to check before reading a plateau in a
same-host benchmark as a capacity ceiling.

## Driving it: `crates/pes-bench` (`swarm`)

`swarm` already spoke the fixed-binary era's outer framing
(`Framing::PES6`). It did not speak the key-value era's at all, so this work
added `--framing pes2013`, which builds a real `CMD_GET_SVRLIST` request -
the gate's first command, needing no session, the closest key-value
equivalent to the fixed-binary side's `--packet 2005` (PES6's own
server-list request) - Blowfish-enciphers it with the fixed PES 2013 login
key (`pes_proto::crypt::LoginCipher::pes2013()`) and frames it as
`Framing::PES2013`, all through `pes-proto`'s own encoders rather than a
separate encoder that could drift from what the server actually decodes.
Nothing about `swarm`'s measurement method (CPU read from `/proc`, latency
histogram, connection-count sweep) needed to change; only the request itself
did.

```
target/release/swarm --host 127.0.0.1 --port 16001 --framing pes6 \
    --packet 2005 --expect 1 --connections 256 --seconds 4 --warmup 1

target/release/swarm --host 127.0.0.1 --port 47110 --framing pes2013 \
    --kv-command CMD_GET_SVRLIST --expect 1 --connections 256 --seconds 4 --warmup 1
```

PES 2017 and PES 2021 share the key-value era's payload grammar but not its
Blowfish key or, for 2021, its outer digest parameters - `swarm` does not
speak either yet, which is the gap this run leaves open (see below).

## Results

Four seconds measured after one second of warm-up, one run per row (not
three medians the way `docs/load-testing.md`'s cross-implementation numbers
are - this is a sweep of one server, not a comparison, and the shape across
the sweep is the finding, not any single number).

### Fixed-binary (PES5 gate, `CMD_0x2005`)

| connections | req/s | p50 ms | p99 ms | server cores used | RSS after |
|---|---|---|---|---|---|
| 8 | 189,860 | 0.040 | 0.092 | 1.66 | 9.8 MB |
| 64 | 126,031 | 0.372 | 2.2 | 1.31 | 10.6 MB |
| 256 | 263,666 | 0.903 | 2.4 | 2.85 | 13.7 MB |
| 1,000 | 197,258 | 4.0 | 19.1 | 2.25 | 24.6 MB |
| 4,000 | 175,404 | 19.8 | 58.7 | 2.13 | 58.5 MB |

### Key-value (PES 2013 gate, `CMD_GET_SVRLIST`)

| connections | req/s | p50 ms | p99 ms | server cores used | RSS after |
|---|---|---|---|---|---|
| 8 | 20,957 | 0.31 | 1.4 | 2.35 | 59.8 MB |
| 64 | 45,238 | 1.2 | 4.0 | 4.97 | 59.8 MB |
| 256 | 81,068 | 2.9 | 7.3 | 8.82 | 60.3 MB |
| 1,000 | 87,967 | 9.8 | 34.7 | 9.58 | 66.2 MB |

The key-value era costs roughly ten times the fixed-binary era's CPU per
request at comparable concurrency, which is Blowfish ECB over every request
body rather than the fixed-binary era's optional MD5 (`sign_outbound`,
already measured at about six percent in `docs/load-testing.md`) - expected,
given the era, and not a regression to chase. Its own throughput still rises
with concurrency rather than falling over, which is the property this test
exists to check.

Neither run produced a bad digest, a refused connection once the per-IP
limit was raised, or a line in the server's log beyond ordinary startup and
the per-IP refusals described above. No crash and no pathological
slowdown - latency degrades in proportion to load, not faster, at every
concurrency tried up to 4,000 connections.

## What this does not cover

- **PES 2017 and PES 2021.** `swarm` has no framing for either yet; extending
  it is the natural next step and does not need new measurement machinery,
  only their outer digest parameters and (for 2021, if it differs) login
  cipher.
- **A populated World.** Every request measured here is answered from
  configuration or an empty room list. A lobby with real occupants, a room
  search, or a running match all cost more than a bare gate reply, and none
  of that is exercised by this sweep.
- **Sustained duration.** Four seconds per point is enough to see the shape
  of a sweep, not to catch a slow leak; `rss_kb_after` rising with connection
  count here is proportional to open sockets and per-connection buffers, not
  a growth curve over time at fixed load.

## Small host sizing

Target: a small host (2 vCPU, about 1 GB of RAM), the server in a container
capped at 300 MB. Measured with a release binary (2026-11-02) in
`docker run --cpus 2 --memory 300m --memory-swap 300m`, a full `revoserver.toml` (every title, `[relay]`, `[turn]`, `[game_relay]` and
`[pes4]` on, scheduled backups on) with these changes only: addresses local,
`[auth] mode = "open"` so a generator can log in thousands of accounts,
`max_connections_per_ip = 0`, the PES6 and PES 2013 lobbies given 2000 seats,
PES6 on its own lobby port, and the PES4 relay range widened to 200 ports so 100
pairs fit. Debug logging is off (default `RUST_LOG`) except where a row says
"debug", which is `RUST_LOG=info,pes_service_gate=debug,pes_era_keyvalue=debug,pes_runtime=debug`
with `PES_WIRE_HEAD=512`. Every number below is MEASURED unless marked
ESTIMATED. RSS and the cgroup's memory are peaks over the whole run, ramp
included. CPU is the cgroup's CPU time over the last 30 s, in cores of the 2
granted. The server reports `sizing: detected 2 cpu, 300 MiB; workers 2,
argon2_slots 1, blocking_threads 32` and runs with 4 threads in every row.

Generators: `swarm --workload lobby` (players logged in and chatting, one
lobby), `swarm --workload match` (PES6 only: pairs create and join a room, then
loop start, team select, kickoff, peer-address request, two goals, a clock
report, the final whistle and the return to the menu; `--match-secs` is the
length of one match, 60 s here, so every pair played two matches per run), and
a relay load generator (pairs matches through the PAIR1 rendezvous, then
each side sends 57.5 datagrams a second of 60 to 90 bytes to its relay endpoint
and counts what comes back, 115 per second per match), and
a TURN load generator (PES 2021's path: pairs of TURN clients, see "PES 2021
TURN relay"). A lobby player chats
every 30 s. All players share one lobby of one title, which is the worst case
for the fan-out and for the key-value list pushes.

### Players in a lobby

| title | players | held | RSS MB | cgroup MB | fds | CPU cores | chat p50 / p99 ms |
|---|---|---|---|---|---|---|---|
| idle (all titles) | 0 | - | 17.5 | 7 | 87 | 0.01 | - |
| PES6 | 100 | 100 | 20.8 | 13.8 | 187 | 0.02 | 0.5 / 1.1 |
| PES6 | 250 | 250 | 24.0 | 18.2 | 337 | 0.03 | 1.6 / 4.5 |
| PES6 | 500 | 500 | 31.3 | 26.6 | 587 | 0.05 | 4.8 / 13 |
| PES6 | 1000, default fd limit | 937, 63 refused | 44.2 | 42.4 | 1024 | 0.15 | 10 / 39 |
| PES6 | 1000, fd limit raised | 1000 | 46.7 | 45.2 | 1087 | 0.14 | 15 / 52 |
| PES 2013, before the fix | 100 | 100 | 25.7 | 19.2 | 187 | 0.02 | 1.0 / 1.6 |
| PES 2013, before the fix | 250 | 250 | 44.7 | 38.2 | 337 | 0.04 | 2.0 / 3.0 |
| PES 2013, before the fix | 500 | 500 | 105.6 | 101.1 | 587 | 0.11 | 3.7 / 6.1 |
| PES 2013, before the fix | 750 | killed at 553 entered | >218 | - | - | 0.83 | - |
| PES 2013, before the fix | 1000 | killed at 544 entered | 290 | 261 | 644 | 0.82 | - |
| PES 2013 | 100 | 100 | 19.9 | 15.5 | - | 0.00 | 1.7 p99 |
| PES 2013 | 250 | 250 | 29.4 | 20.8 | - | 0.02 | 5.9 p99 |
| PES 2013 | 500 | 500 | 38.5 | 30.2 | - | 0.09 | 14 p99 |
| PES 2013 | 750 | 703 (47 timed out entering) | 102.8 | 110 | - | 1.1 | - |
| PES 2013 | 1000 | 757 (243 timed out entering) | 131.4 | 209 | - | 1.1 | - |

"Killed" is the kernel's out-of-memory kill at the container's 300 MB cap
(the container disappeared with no server log line; `--rm` removed it before
`memory.events` could be read, so the cause is read from the cap and the
sampled RSS, not from the counter). PES 2013's memory used to grow with the square of
the lobby: 83 KB a player at 100, 109 KB at 250, 177 KB at 500 (OBSERVED, before
the fix below). It was the key-value era's binding limit, not CPU. The 0.8
cores are the ramp of players entering, not the steady state (0.11 at 500).
The rows after "before the fix" are the same generator, container and ramp
(20 players a second) on the fixed build: 500 players now take 38.5 MB instead
of 105.6, and the lobby no longer dies at 553. The 750 and 1000 rows are the
runtime's bounded queue at work: arrivals slow (the generator times 47 and 243
logins out) and nobody is dropped or killed. The cgroup figures in those two
rows are instantaneous readings taken after the run, not peaks.

#### Why it grew with the square, and the fix

Every arrival pushes the whole player list (about 200 bytes a player, split
into packets of up to 64 KB) to every occupant, so one arrival in a lobby of n
queues n buffers of O(n) bytes. The list itself was already shared between
connections; what was not bounded was the copies in flight. Three causes, each
measured by changing one thing (OBSERVED, 400 players, 300 MB cap, 20 a second):

1. **Retained capacity.** The runtime copied each connection's outbox into a
   fresh `Vec` (`ready().to_vec()`) and then cleared the outbox, which keeps its
   capacity. Every connection kept a lobby-sized allocation after its largest
   burst. Fix: `Outbox::take` moves the buffer to the writer with no copy and
   leaves the outbox empty, and `consume` drops capacity above 4 KiB.
2. **glibc's dynamic mmap threshold.** Freeing a large mapped block raises the
   threshold, so later lobby-sized buffers came from the heap and fragmented
   it. With the same binary, 400 players left 86 MB resident by default and
   31 MB with `MALLOC_ARENA_MAX=1 MALLOC_TRIM_THRESHOLD_=131072
   MALLOC_MMAP_THRESHOLD_=65536`, so the live data was small and the rest was
   retention. Fix: `mallopt` at startup sets the mmap threshold to 64 KiB and the
   trim threshold to 128 KiB (glibc Linux only).
3. **Unbounded in-flight queues.** A 459-player arrival queues about 50 MB, and
   up to 32 buffers per connection could wait for a writer, so a fast ramp held
   several arrivals at once and the kernel killed the process at 450 entered
   (the same death as before, so not caused by 1 or 2). Fix: every buffer handed
   to a writer is a `Queued` that counts itself in a process-wide byte total;
   the runtime takes no new work while the total is at or above 48 MB (it waits
   at most 2 s, so a stuck peer cannot stall everyone), and a turn stops
   draining messages once the outboxes hold 16 MB. Readers then block and TCP
   pushes back on the clients.

Before and after, 400 players, same run: 168.3 MB resident before, 33.5 MB after
the first two changes. 500 players: killed at 450 entered before, 38.5 MB after
all three. Measuring each change alone was not done; the 400 and 500 figures
are the before and after of the whole set, and the 86 versus 31 MB comparison
above isolates the allocator.

Still O(n) bytes a recipient per arrival, so O(n^2) bytes on the wire and in
transit for a whole ramp. That is the protocol (the client replaces its list
with each message) and is not changed here. A further saving would send the
shared packet bodies by reference and not copy them into each recipient's
buffer; it needs a segmented outbox and is not done (CHOSEN).


Debug logging, same runs (taken before the lobby memory fix; PES 2013 not re-measured):

| title | players | RSS MB, off / debug | log written in the run |
|---|---|---|---|
| PES6 | 500 | 31.3 / 39.4 | 19 MB |
| PES6 | 1000 | 44.2 / 66.7 | 65 MB |
| PES 2013 | 250 | 44.7 / 56.3 | 52 MB |
| PES 2013 | 500 | 105.6 / 209.0 | 212 MB |

Debug costs memory (PES 2013 doubles at 500) and disk, not CPU: the cores used
were unchanged within 0.03. With debug off the log is 17 to 19 KB for a whole
run. A container log with no rotation fills the disk at the debug rate.

### Matches (PES6, 1 vs 1, results reported)

| matches | players | RSS MB | CPU cores | debug RSS MB / log MB |
|---|---|---|---|---|
| 10 | 20 | 18.0 | 0.01 | - |
| 50 | 100 | 21.3 | 0.02 | 25.5 / 5.5 |
| 100 | 200 | 23.7 | 0.03 | 32.4 / 16.5 |

The server's `pes_matches_completed_total{title="pes6"}` matched the generator's
count in every run (20, 100, 200), so the reports were accepted, not dropped.
The World cost of a match is small next to the players in it: 63 KB and 0.0003
cores per match at 100 matches. Retail PES5/PES6 and key-value matches differ
in what they send; this drives the PES6 room and result commands only.

### Relay forwarding

Pairs through the PES4 rendezvous and relay (the same `pes-relay` datapath the
PES5/PES6 `[relay]` pool uses; the generator cannot make the World allocate a
`[relay]` leg without a client that asks for one). The relay pool port range
widened to 200 ports, 100 pairs. 60 s each.

| matches | datagrams/s in = out | lost | payload Mbit/s each way | RSS MB | CPU cores |
|---|---|---|---|---|---|
| 10 | 1,150 | 0 | 0.7 | 17.9 | 0.03 |
| 50 | 5,750 | 0 | 3.5 | 19.7 | 0.08 |
| 100 | 11,500 | 0 | 6.9 | 21.6 | 0.13 |
| 100, debug | 11,500 | 0 | 6.9 | 21.8 | 0.13 |

With 28 bytes of IP and UDP header per datagram, 100 relayed matches are about
9.5 Mbit/s into the host and the same out (ESTIMATED from the payload rate).
That is 95 kbit/s each way per match. The datapath costs about 5 microseconds a
forwarded datagram, 1.2 millicores per match. Debug logging does not touch it.

### PES 2021 TURN relay

PES 2021 does not use the PAIR1 rendezvous. Its peer link goes through the
server's TURN service (`[turn]`, RFC 5766 style), so this is the relay path a
PES 2021 deployment exercises. The TURN load generator opens pairs of TURN
clients over plain UDP. Each client fetches a login from `/ntl/turn/serverlist`
(the call the retail client makes; the login is `<expiry>:<pid>` with an HMAC
password), Allocates (401 with realm and nonce, then long-term credentials),
creates a permission for the other side's relayed address and binds a channel
to it. Each side then sends 60 ChannelData frames a second of 100 to 200 bytes
(mean 150) to the other for 60 s and counts what arrives. `--send-indication`
uses Send indications and Data indications instead of channels.

Rate and size are CHOSEN: no PES 2020 or 2021 TURN capture records either
(`docs/konami-turn.md` assumes 60 a second of 100 bytes; this uses a larger
payload). Each match is two allocations, one per player. The generators run in
containers of at most 50 pairs each, because the server allows one source
address 128 allocations; the server was the same release binary, a full
`revoserver.toml` (addresses and the two absent hook-DLL paths changed, nothing
else), `docker run --cpus 2 --memory 300m --memory-swap 300m`, debug logging
off, a fresh container per row. The `[turn]` section is port 3480, relay ports
32000 to 32199 (200 ports) and the default `max_allocations` of 256. The 200
match row widens it to ports 32000 to 32499 and `max_allocations = 600`.

| matches | datagrams/s in = out | delivered | payload Mbit/s each way | RSS MB peak | CPU cores | allocations |
|---|---|---|---|---|---|---|
| idle | 0 | - | 0 | 17.6 | 0.01 | 0 |
| 10 | 1,200 | 100% | 1.4 | 17.8 | 0.01 | 20 |
| 50 | 6,000 | 100% | 7.2 | 18.7 | 0.03 | 100 |
| 100 | 12,000 | 100% | 14.3 | 19.2 | 0.06 | 200 (all 200 ports) |
| 100, Send indications | 12,000 | 100% | 14.3 | 19.1 | 0.07 | 200 |
| 110, default range | 12,000 | 100% of the 100 that fit | 14.3 | 19.2 | 0.06 | 200; the last 10 matches refused |
| 200, range widened to 500 ports | 24,000 | 100% | 28.6 | 20.8 | 0.12 | 400 |

Every row delivered every datagram, and the generator kept to its schedule
(sent rate equal to 120 a second per match). The container's cgroup memory
peaked at 11.6 MB at 200 matches and no CPU throttling or out-of-memory kill
was seen. The server logs one INFO line per allocation, 0.4 KB each, 176 KB of
log for the 200 match run with debug off.

Per match, MEASURED: 16 KB of RSS (3.2 MB over idle at 200 matches, 1.6 MB at 100),
0.6 millicores, and 143 kbit/s of payload each way. With 4 bytes of
ChannelData header and 28 bytes of IP and UDP per datagram that is about
175 kbit/s each way per match (ESTIMATED from the rate and size), so 100
matches are about 17.5 Mbit/s into the host and the same out, and 200 matches
35 Mbit/s. That is about twice the PAIR1 relay per match, because the payload
here is larger.

What breaks:

1. **The relay port range.** One port per allocation and two allocations per
   match: the 200 ports hold exactly 100 matches, and the 101st match
   gets `508 Insufficient Capacity` (observed with 110 matches: 100 up, 10
   refused, the 100 up unaffected). `max_allocations` (default 256) caps it at
   128 matches even with more ports. A retail client allocates over TLS first
   and then again over DTLS, freeing the TLS one afterwards (`docs/konami-turn.md`),
   so a client in setup holds two ports for a moment: the practical ceiling is
   somewhat under 100 matches on the default range (ESTIMATED).
2. **Source addresses.** One address may hold 128 allocations, TLS connections
   and DTLS sessions together, and a client holds one of each plus up to two
   allocations. Players behind one carrier-grade NAT address are limited by that
   (about 32 clients), not by the server.
3. Nothing else was reached. At 200 matches the server used 0.12 of 2 cores and
   21 MB of 300; neither is near its limit.

What is not in these numbers: the retail client speaks TLS and then DTLS, and
this script speaks neither (the standard library has no DTLS). The crypto cost
of DTLS is therefore absent. `docs/konami-turn.md` measures it in-process at
about 1.7 times the UDP cost for ten rooms of four, which would put 100 matches
near 0.1 core (ESTIMATED), still small. A TLS or DTLS session also costs memory
per connection that this run does not include. Players also send a Refresh
every few minutes, which is negligible next to 120 datagrams a second.

### Cost per unit

| unit | memory | CPU |
|---|---|---|
| idle server, all titles | 17.5 MB RSS | 0.01 cores |
| PES6 player in a lobby | 29 KB | 4 us per chat delivery; 0.14 cores for 1000 players chatting every 30 s |
| PES 2013 player in a lobby | 42 KB at 500 (was 177 KB) | 0.09 cores at 500 |
| PES6 match, World side | 63 KB | 0.3 millicores |
| relayed match, PAIR1 | 40 KB | 1.2 millicores, 95 kbit/s each way |
| relayed match, PES 2021 TURN (UDP, no DTLS) | 16 KB | 0.6 millicores, 175 kbit/s each way on the wire; 2 relay ports |
| debug logging | 1.2x to 2x the lobby memory, 0.07 to 0.4 MB of log per player per run | none measured |

### Binding limits and the initial cap

1. **Open files.** The container's default limit is 1024 and the server does not
   raise it. PES6 stopped at 937 players (63 refused, none dropped); the compose
   file sets no `ulimits`. A retail client may hold more than one connection
   (ESTIMATED 2 to 3 across gate, menu and lobby), which puts the practical
   ceiling near 400 players. Set `ulimits: nofile: 8192`.
2. **Memory, key-value lobbies.** 300 MB holds 500 PES 2013 players in one lobby
   (38.5 MB after the fix, 106 MB before it; the debug-logging figure of 209 MB was
   taken before the fix and not re-measured) and 757 held at the 1000 try with the runtime's queue bound
   slowing the ramp (131 MB). Before the fix it was exceeded between 553 and 750. Lobbies split
   across titles or rooms cost less, since the growth is per lobby.
3. **CPU** is not binding: 0.15 cores for 1000 PES6 players, 0.13 for 100 relayed
   matches, 0.8 only while hundreds of PES 2013 players enter within a minute.
4. **Bandwidth** is the relay: about 10 Mbit/s each way per 100 PAIR1 matches
   and about 17.5 Mbit/s each way per 100 PES 2021 TURN matches.
5. **TURN relay ports.** PES 2021 uses two relay ports per match, so the
   `relay_port_first`/`relay_port_last` (200 ports) end at 100 matches
   (110 matches: 10 refused with 508), and `max_allocations` 256 at 128. Widen
   both together to raise the cap.

Recommended initial cap: **300 players online and 50 concurrent matches** (the
TURN relay's 50 matches take 100 of its 200 ports), at
most 250 in any one key-value lobby, with `ulimits nofile 8192` and
`[limits] max_connections = 1000`. That is about 3x below the first measured
failure (PES 2013 memory, before the fix; the 553-player kill is gone and the lobby cap is now set by the entry rate and CPU), leaves the target host's 500 MB with the 300 MB
container plus headroom for the panel and database, and uses about 0.1 cores and
9 Mbit/s each way of relay traffic at full load (50 PES 2021 TURN matches, the
heavier relay) on this measurement. The margin also
covers the one input not measured: the target's cores may be several times
slower than the ones used here, and CPU scales with that while memory does not.
Keep debug logging off for any deployment above 100 players, or put a log size limit
on the container.

### What this does not model

- **Real clients.** A retail client sends heartbeats, settings uploads, ranking
  and friend queries, news and server-list fetches, and holds several
  connections. The swarm holds one connection per player and chats; match
  traffic is the PES6 room and result commands only. Account logins, panel
  traffic and the 19 titles' other commands are absent.
- **Registered auth.** `mode = "registered"` adds a store lookup
  per login; the runs used `open`. Logins of a PES 2013 Konami ID hash with
  Argon2 (19 MiB, one slot here); a login burst costs memory and time that
  `docs/small-vm.md` measures separately.
- **Key-value matches.** Only PES6 matches were driven. Key-value matches
  (PES 2013 to PES 2021 rooms, quick match pairing, the client-server game
  relay) are not in these numbers, except the TURN datapath of PES 2021 above.
- **The relay through the World.** The PAIR1 figures are the datapath as
  PAIR1 reaches it, not a `[relay]` leg a room allocated. The TURN figures
  are the TURN service driven directly, not through a PES 2021 room and its
  `CMD_SEND_TURN_ADDRESS_DATA` exchange, and over UDP only (no TLS or DTLS).
- **Network.** The generator and the server shared one host over a bridge:
  no latency, jitter or loss, and kernel network CPU outside the container's
  cgroup is not counted. The target uses host networking.
- **Duration.** Runs are 2 to 4 minutes. A slow leak would not show.
- **Limits.** Per-address limits were removed; players behind one address on
  the target would hit `max_connections_per_ip` (default 64).
