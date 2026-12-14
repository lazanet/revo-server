# Operations

Running `revoserver` day to day: starting and stopping it, upgrading it,
backing up and restoring its data, its health and metrics endpoints, and its
logs. `docs/setup.md` is where to start for building it and pointing a client
at it for the first time; this is what comes after that.

## Starting and stopping

Start it directly, or through `deploy/revoserver.service` (systemd) or
`deploy/docker-compose.yml` (a container). Both examples are annotated with
why their timeouts are set the way they are.

Stopping it - `SIGTERM` (`systemctl stop`, `docker stop`, plain `kill <pid>`)
or `SIGINT` (Ctrl-C) - runs a graceful shutdown (`crates/pes-server/src/ops.rs`):

1. Stop admitting new connections on every listener. A connection already
   open is untouched - a match in progress plays to its own end.
2. If anyone is mid-match, post a warning to every connection with a profile
   selected ("This server is shutting down in `shutdown_grace_secs` seconds.",
   delivered as ordinary chat - see `World::broadcast_notice`) and wait out
   `shutdown_grace_secs` (default 30). If nobody is mid-match, this step is
   skipped entirely: nobody idling in a lobby is owed a wait.
3. Take one more backup, if `[backup]` is configured (see below).
4. Return, which lets the write-ahead log's drain finish flushing before the
   process exits - see `crates/pes-server/src/durability.rs`.

A **second** `SIGTERM`/`SIGINT` at any point after the first skips the rest
of this and exits immediately (exit code 143 for `SIGTERM`, 130 for
`SIGINT` - the shell convention of 128 + signal number). An operator who
signals twice has already said the graceful wait is too long.

A clean shutdown exits 0. `crates/pes-server/tests/startup.rs`
(`sigterm_flushes_and_exits_cleanly`, `sigint_also_flushes_and_exits_cleanly`)
spawns the real binary and checks this.

## Upgrading

1. Build or pull the new version.
2. Send `SIGTERM` (or `docker stop` / `systemctl stop`) to the running
   process, and give it at least `shutdown_grace_secs` to finish - the
   examples in `deploy/` already set their own stop timeouts to match.
3. Start the new binary against the same `database`, `event_log` and
   `accounts_file`. The event log is replayed into the database before the
   new process accepts a connection (`durability::start`), so nothing from
   the old process's last few turns is lost between the two.

There is no live schema migration story beyond what `pes-storage-sqlite`
already does at `open` (see its own `init`); a version that changes the
`Event` enum's shape can fail to replay an older log's records, which is
reported per-record and skipped rather than refused (see
`durability::start_compacting_at`'s replay loop) - check the log for
"skipping an unreadable record" after an upgrade that touched the event
format.

## Backup and restore

`crates/pes-server/src/backup.rs`, on top of `pes_storage_sqlite::backup_to`.

**What a backup is a snapshot of.** `config.database` is a *projection* the
write-ahead log (`config.event_log`) feeds; the log is the actual durability
boundary (see `durability.rs`'s module doc). A backup is a consistent
snapshot of the projection as of the moment it ran - `VACUUM INTO`, SQLite's
own online-backup statement, which does not block a concurrent writer. That
is everything up to the database's last synced checkpoint, which in the
normal case lags the log by at most a few turns (`durability::compact_if_due`
syncs before every compaction, and the drain syncs after every batch that
contains something worth an fsync - see `durability::must_sync`). **The gap
between a backup and the log's own tail is not covered by the backup file
itself** - see "Restoring" below for what closes it.

**Manual, on demand:**

```sh
revoserver backup [<dir>] --config revoserver.toml
```

Takes one snapshot into `<dir>` (or `[backup].dir` if `<dir>` is omitted) and
exits without starting any service. Also run automatically as the last step
of a graceful shutdown, when `[backup]` is configured.

**Scheduled:**

```toml
[backup]
dir = "/var/lib/revoserver/backups"
interval_secs = 3600
keep = 24
```

`interval_secs = 0` (the default) is off. The first backup comes one interval
after start, not at start, and a tick that finds nothing written to the
database (or its `-wal`) since the newest backup takes none; the same holds for
the backup before a graceful shutdown. The manual `revoserver backup` always
writes one. `keep` rotates: past this many
files in `dir`, the oldest (by filename, which is a zero-padded Unix
timestamp - see `backup::backup_name`) are deleted; `keep = 0` keeps every
one ever taken, for a deployment that would rather manage rotation itself
(an external snapshotting filesystem, a backup appliance).

**Restoring:**

1. Stop the server.
2. Copy the backup file over `config.database` (or point `database` at it
   directly).
3. **Also restore `config.event_log`** if you have a copy of it from at or
   after the backup's time - without it, whatever the log held past the
   backup's checkpoint and had not yet reached the database is gone, which is
   normally a handful of turns. If the event log is not restorable, expect to
   have lost that gap: a match result, a saved setting, a profile created in
   the last few seconds before whatever caused the restore.
4. Start the server against the restored files. `durability::start` replays
   whatever the event log holds past the database's own checkpoint before
   accepting a connection, so the two do not need to already agree.

## Chat log retention

`[chat]` in `revoserver.toml` also governs the moderation chat log
(`docs/admin.md`'s `/admin/chat`), not just banned words:

```
[chat]
retention_secs = 2592000       # 30 days, the default; how long a row is kept
purge_interval_secs = 86400    # once a day, the default; how often it is purged
```

A background task (`main.rs`, next to the scheduled-backup task) calls
`SqliteStorage::purge_chat_log` on this interval, deleting rows older than
`retention_secs`. `purge_interval_secs = 0` turns the schedule off - the log
then only shrinks if something else calls `purge_chat_log` by hand - and an
empty `database` also disables it, the same as scheduled backups, since there
is nothing to purge. A run that finds nothing to delete logs nothing; one that
deletes something logs the count at `info`.

## Health and metrics

`crates/pes-server/src/metrics.rs`, off by default
(`[observability] port = 0`). Once configured:

- `GET /healthz` - liveness. `200` while the process is up and every World
  runtime task is still running (`crates/pes-server/src/main.rs`'s
  `WorldTasks`); `503` the moment one of them ends, which this server already
  treats as fatal and exits after logging.
- `GET /readyz` - `200` once start-up has bound every configured listener;
  `503` before that.
- `GET /metrics` - Prometheus text exposition format: `pes_up`, `pes_ready`,
  `pes_uptime_seconds`, players online per title
  (`pes_players_online{title="..."}`), TCP connections open across every game
  listener (`pes_connections_open`), matches in progress and completed
  (`pes_matches_in_progress`, `pes_matches_completed_total`), open rooms
  (`pes_rooms_open`), accepted logins (`pes_logins_accepted_total`), the event
  log's size on disk (`pes_event_log_bytes`), and the last successful backup's
  time (`pes_last_backup_timestamp_seconds`).

`[observability] bind` defaults to `127.0.0.1`: `/metrics` names operational
detail (titles served, players online) a deployment may not want reachable
from the same interface the game ports sit on, and `/healthz`/`/readyz` are
for a supervisor on the same host or a container platform's own health-check
network, not for a player. Both example units in `deploy/` poll `/healthz`
from inside the same host or container, which is exactly the case that
default is for.

## Logs

`RUST_LOG` controls verbosity the same way it does for any `tracing`-based
binary (`info` by default); everything goes to stdout/stderr, which is what
both `deploy/` examples expect - systemd's journal and docker's own log
driver both capture that without any configuration in this project. There is
no log file and no rotation built into `revoserver` itself: an operator who
wants one manages it the way they would for any other stdout-logging
service (the journal's own retention, or docker's `log-opts`).

## Relay probe (diagnostic, off by default)

PES 2021's co-op peer records carry no addresses, so its session can only be
meant for the game relay (`game_sycom:"SC"` in `CMD_GET_GAMERELAY`), whose
protocol is not known. `[relay_probe]` finds it out:

    [relay_probe]
    enabled = true
    port = 3999          # UDP, advertised and bound
    host = ""            # advertised address; empty means advertise_ip
    bind = ""            # interface; empty means every interface

With it on, `/gamerelay` answers `SC` (`gamerelay_index` 1, `ip_addr` the
host, `port`, `grid` 1) for a PES 2021 player in a co-op group or room, and
`P2P` for everyone else. The UDP port logs every datagram (source, length,
first 256 bytes in hex) at info and to `relay-probe.log` beside the database
(the working directory when the database is memory). It sends nothing back,
except to a datagram that is a STUN binding request, which gets a binding
success (CHOSEN). PES 2017's Team Play lobby is not covered: it needs the room
kind, which the gate cannot see.

## PES4 pairing and relay (off by default)

PES4 has no server; two clients play peer to peer over UDP. `[pes4]` runs a
pairing service that hands two players who name the same code the two ends
of a relay pair, which their hooks (`tools/dnshook`, `[pes4]`) send the match
through, so neither forwards a port (`docs/pes4-network.md`):

    [pes4]
    enabled = true
    port = 15739              # UDP; every player's hook names this
    advertise_ip = ""         # handed out as the relay's; empty is advertise_ip
    relay_port_first = 31000  # two ports per match, open them on the firewall
    relay_port_last = 31199
    expect_source = true      # accept each side only from the address it asked from

With `expect_source`, players should reach the pairing port at the same
address the relay advertises. The log shows `pairing: waiting for the other
side`, `pairing: paired, relay pair allocated` with both ends, and a
`pairing: relay pair state` line (latched sides, bytes, drops) each time a
paired side asks again, about every 15 seconds.

## Game relay (off by default)

`[game_relay]` is used by the Team Play and co-op rooms of PES 2014 to PES 2021 (`docs/coverage.md`). It gives each PES 2021 co-op match (and with `quick_match` each
quick match) its own UDP port and forwards every datagram that arrives there,
unchanged, to the other players that have sent to it. `/gamerelay` then
answers `SC` with that port. It is a test of whether Konami's relay was only a
forwarder, not a working relay yet; see `docs/konami-game-relay.md` for the
design and what a live run must check.

    [game_relay]
    enabled = true
    host = ""            # advertised address; empty means advertise_ip
    bind = ""            # interface; empty means every interface
    port_first = 41000   # UDP, one port per live match
    port_last = 41099
    idle_secs = 120      # a port with no datagram this long is freed
    quick_match = false

`host` must be an address the clients' LAN interface reaches, and the port
range must be reachable over UDP (published, for a container). When both this
and `[relay_probe]` are on, a player this relay serves gets its port and
everyone else the probe's. Logs go to target `game_relay`;
`RUST_LOG=info,game_relay=debug` adds the hex of each sender's first 32
datagrams.
