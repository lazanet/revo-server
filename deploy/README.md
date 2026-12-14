# Putting TLS in front of the account panel

The account panel (`crates/pes-server/src/web.rs`) speaks plain HTTP only.
`Caddyfile` and `nginx.conf` in this directory are working examples of a
reverse proxy that terminates TLS for it; pick whichever this host already
runs, or Caddy if it runs neither (it gets a certificate on its own, nginx
does not).

## Why a reverse proxy and not TLS built into the server

**Chosen.** A full TLS stack - certificate loading, renewal, SNI, cipher
configuration - is a lot of code and ongoing maintenance for a page this
small, and the project already draws this line the same way for game clients:
see `tools/tls-front/`, which exists because PES 2013's client itself requires
TLS on one endpoint. rustls behind a config flag was considered and rejected
for the same reason `tools/tls-front/` is a separate script rather than
something built into `pes-service-gate`: certificate provisioning and renewal
is the actual hard part of "serve TLS", a reverse proxy already solves it well
and for free (Caddy) or with tooling every operator already has (nginx +
certbot), and this project is small on purpose (see `CONTRIBUTING.md`).

## Steps

1. Point the domain's DNS at this host.
2. Configure the panel to listen on loopback only, so nothing but the proxy
   can reach it directly, and to trust that proxy's forwarded address:

   ```toml
   [web]
   port = 8080
   bind = "127.0.0.1"
   secure_cookie = true
   public_url = "https://pes.example.com"
   trusted_proxies = ["127.0.0.1"]
   ```

   `secure_cookie = true` makes the session cookie `Secure`, so a browser
   never sends it back over plain HTTP; do not set it until step 3 is in
   place; a plain-HTTP origin trying to sign in against a `Secure` cookie is
   just a login that never appears to work.

3. Run Caddy or nginx from this directory's example, adjusted for the real
   hostname and (for nginx) a certificate.

4. Confirm from a browser: the site is `https://`, the cookie set on login
   shows `Secure` in devtools, and plain `http://pes.example.com` redirects.

## `trusted_proxies`, and why it matters

`WebConfig::trusted_proxy_addrs` (`crates/pes-server/src/config.rs`) and
`web_security::effective_peer` (`crates/pes-server/src/web_security.rs`)
together decide which address the panel's per-IP rate limits and bans apply
to. Behind a reverse proxy, every request's TCP peer is the proxy itself -
without `trusted_proxies`, every visitor shares one rate limit, which is safe
(it fails toward limiting too much, never too little) but useless as a
per-visitor control.

Listing the proxy's own address in `trusted_proxies` tells the panel to read
`X-Forwarded-For` instead, but **only** for a connection that already arrived
from that address. A request that reaches the panel directly (which `bind =
"127.0.0.1"` should prevent, but a misconfiguration might not) cannot claim
its own forwarded address to reset a rate limit or evade a ban, because the
header is only believed once the TCP peer itself is on the trusted list. See
`web_security::tests` for this checked directly, and
`web::tests::an_unconfigured_deployment_ignores_a_self_reported_forwarded_address`
for the same thing through `WebApp::route`.

Only ever list a proxy this deployment actually runs. Listing an address you
do not control lets whoever holds it forge the client address your rate
limits and bans key on.

## What this does not cover

TLS for the game services themselves (the binary and key-value protocols on
their own ports) is a separate question with a separate answer per era - see
`tools/tls-front/` for PES 2013's one TLS-requiring endpoint, and
`docs/security.md` for what is and is not protected on the wire for the
protocol families this project serves.

# Full deployment

`revoserver.full.toml` and `docker-compose.yml` serve every title the server
supports (PES4 relay pairing, PES5, WE9, WE9 LE, PES6, WE2007, PES 2008 to
PES 2021; Metal Gear Online 2 has no service) with no public registration (an admin creates each account), scheduled backups, a health endpoint,
and Caddy terminating TLS for the panel.

0. Docker with the Compose v2 plugin (`docker compose`; the old `docker-compose` binary is not tested). Building takes a few minutes; on a small host add `--build-arg CARGO_JOBS=2` to `docker compose build`.
1. Copy `revoserver.full.toml` to `deploy/revoserver.toml`. Change the lines
   marked CHANGE: `advertise_ip` (the public address game machines reach, or
   "auto"), `public_url`.
2. Replace `pes.example.com` in `Caddyfile.compose` with the real host name and
   point its DNS A record at this host. Open TCP 80, 443 and the game ports in
   `docker-compose.yml`, UDP 3478 and 3479 (STUN), and UDP 31200 and
   31000-31019 (PES4 pairing and relay). The compose file publishes every TCP port the configuration binds: 13 gates (one per title, or one per group of titles told apart per connection: PES 2015 and PES 2016 on 15800, PES 2017 to PES 2021 on 10000), the four service ports 20200 to 20203 that every title shares (lobby, menu, account, chat; each connection is served as the title its first frame or its gate connection names), WE2007's own gate 20881, PES 2009's web ports 20080 and 20443, and port 80. `docs/networking.md` has the table.
Optional installs for PES 2011, 2012,
   2013 and PES 2021 live data are commented in `revoserver.full.toml`; mount
   them in compose first.
   Modes that need the operator's own install (commented `[myclub]` in the
   config; mount the install in compose first) and fail without it: PES 2020
   myClub and events (no manager offered, `CODE:VNBP_0002`), PES 2015 to
   PES 2019 myClub (no starter squad or manager; PES 2015 and PES 2016 read
   `pes2015_game_dir` and `pes2016_game_dir`), PES 2021 myClub economy,
   and PES 2021 live data (the client is told there is nothing to download).
   PES 2011 to PES 2013 Master League Online still runs without an install, with
   every player rated and priced alike.
   The fixed-binary titles' in-game browser (PES5, WE9, PES6, WE2007) dials
   port 80 of the ranking URL's host over plain HTTP. Host port 80 belongs to
   the discovery service, so the downloaded toml moves that client port to
   `[web] browser_port` (8081 in the full config). Compose publishes 8081
   from Caddy (`Caddyfile.compose`), which forwards only `/ranking/*`,
   `/pes5ec/ranking/*` and the PES5 player page to the panel and answers 404
   for everything else. Open TCP 8081 as well.
3. Put the client hook where the panel's per-game zips can find it: unpack
   `pes-dnshook-<tag>-windows.zip` (Releases page; a local build is renamed to `dinput8.dll`, see "Cutting a release")
   into `deploy/hook/`, so that `deploy/hook/32-bit/dinput8.dll` and `deploy/hook/64-bit/dinput8.dll` exist (`unzip pes-dnshook-<tag>-windows.zip -d deploy/hook`).
   Without them the zip has the toml but no DLL.
   For FL27's download, also put `fl27-online.dll` (built from `tools/fl27-online`, see "Cutting a release") at `deploy/hook/64-bit/fl27-online.dll`; without it the account page offers no FL27 zip.
4. `docker compose -f deploy/docker-compose.yml up -d --build`.
5. Create the first admin (the only account made outside the panel), then log
   in at `https://<host>/login` and create each tester's account on
   `/admin/accounts/new`:

   ```sh
   docker compose -f deploy/docker-compose.yml exec -e PES_ADMIN_PASSWORD='a long password' \
     revoserver revoserver --create-admin yourname --config /data/revoserver.toml
   ```

6. The full configuration runs `[auth] mode = "registered"` and
   `steam_login = "linked"`: nobody can play without an account. Tell players
   to log in on the panel with the username and password you created for
   them, then link their game there (a CD key for the older titles, the Konami ID login shown under "Log
   in from the game", or Steam for PES 2017 to PES 2021) before they start the
   game. A login for anything not linked is refused and creates no account.
   The table in `docs/admin.md`, "`[auth] mode`", lists each title.
7. Confirm: `curl -fs http://127.0.0.1:9000/healthz` inside the container
   (`docker compose ... exec revoserver curl -fs http://127.0.0.1:9000/healthz`)
   prints `ok`, `https://<host>/` loads, a downloaded game zip (for example `/account/download/pes2013`) holds `dinput8.dll`, `pes-dnshook.toml` and `README.txt`,
   and the startup log has `scheduled backups on`.

### Sizing

Nothing needs to be set. At startup the server reads its CPU limit (cgroup v2
`cpu.max`, v1 `cpu.cfs_quota_us`/`cpu.cfs_period_us`, else the OS's available
parallelism) and its memory limit (cgroup `memory.max` / `memory.limit_in_bytes`,
the smaller of that and the host's `MemTotal`; Windows uses the CPU count and
assumes 1 GB), prints one line, and sizes from it:

    sizing: detected 1 cpu, 1024 MiB; workers 1, argon2_slots 1 (19 MiB of hash blocks), blocking_threads 64

Password hashing is the only login cost that scales with a burst: 19 MiB and
about 30 ms of one core per Argon2 hash (parameters unchanged, so existing
hashes verify).

| Key | Env | 0 (auto) means | Meaning |
|---|---|---|---|
| `workers` | `PES_WORKERS` | one per CPU, at most one per 64 MiB | Tokio workers. |
| `argon2_slots` | `PES_ARGON2_SLOTS` | half the CPUs rounded up, at most 1/8 of memory in 19 MiB blocks, at least 1 | Hashes running at once. Logins beyond it queue (up to two minutes), they are not refused. |
| `blocking_threads` | `PES_BLOCKING_THREADS` | one per 16 MiB of memory, 32 to 512 | Cap on tokio's blocking pool. Work beyond it queues. |

Environment wins over the file, the file over auto. Examples: 1 vCPU / 1 GB gives 1 / 1 / 64; 2 / 4 GB gives 2 / 1 / 256; 16 / 64 GB gives 16 / 8 / 512.

Measured 2026-10-28, release build, fresh container
`--memory=1g --cpus=1`, 200 simultaneous web logins (`crates/pes-bench`):
all 200 succeed, p50 3.0 s, p99 5.9 s, peak RSS 42 MB (500 logins: p50 7.6 s,
p99 15.0 s, 41 MB). Before the bound the same burst was OOM-killed with 147 of
200 connections dropped. Only PES 2013 and PES 2011 Konami ID logins on an
account with no game password yet reach Argon2 from a game (the first login
stores it); every other title's login is a token, serial, digest or ticket
comparison. 200 such logins at once from 20 addresses
(`crates/pes-bench`): all succeed, p50 0.6 s, peak 38 MB, where
the unbounded build peaked at 216 MB. Details: `docs/small-vm.md`.

A bare-metal host uses `revoserver.service` and the same config with the
`/data` paths changed.

## Backups and restore

The full config writes a snapshot of the database to `/data/backups` every
hour and keeps the newest 48 (`[backup]`, `docs/operations.md`). A graceful stop
writes one more. `pes_last_backup_timestamp_seconds` on `/metrics` is the time
of the last successful one; alert if it is more than two hours old.

The backups are on the same volume as the database, so they do not survive the
host's disk. Copy them off the host on a schedule, for example from cron:

```sh
docker compose -f deploy/docker-compose.yml cp revoserver:/data/backups ./offsite/
```

A backup is the database as of its last synced checkpoint. The event log beside
it (`pes.db.events`) holds what came after, normally a few seconds. A restore
from a backup file alone loses that gap.

A manual snapshot, any time:

```sh
docker compose -f deploy/docker-compose.yml exec revoserver revoserver backup --config /data/revoserver.toml
```

**Restore runbook** (drilled 2026-10-20 on a throwaway server: an account
registered on the panel, a scheduled backup and a manual `revoserver backup`
taken, a graceful stop, the newest backup copied to a new empty data directory
as `pes.db` with no event log, a start on it, and the same account logged in
with its password; a wrong password was refused):

1. Stop the server: `docker compose -f deploy/docker-compose.yml stop revoserver`.
2. Keep the damaged files rather than deleting them. The server is stopped, so
   reach the volume with a throwaway container, for example
   `docker run --rm -v <project>_pes-data:/data debian:stable-slim sh`. In the data volume, move
   `pes.db`, `pes.db-wal`, `pes.db-shm` and `pes.db.events` to a folder named
   for the date.
3. Pick the newest file in `backups/` (names are `pes-<unix-seconds>.db`; the
   largest number is the newest) and copy it to `pes.db`. If an older copy of
   `pes.db.events` from at or after the backup exists, put it back beside it.
4. Start: `docker compose -f deploy/docker-compose.yml start revoserver`.
5. Check the log for `persistence up` and `stored state restored`, log in on the
   panel with an existing account, and check the health endpoint.

Run this drill again on the real host before going public: take a backup,
restore it into a second compose project (`-p restoretest`, other host ports),
and log in there.

## `replace_duplicate_login` per title

Off by default, and the full config leaves it off. It is one flag for the
whole server. When on, a login of an account closes the account's older
connections on the same title that have chosen a profile
(`World::on_authenticated`), and it also turns off the refusal of the same
Steam account from a second address on PES 2017 and PES 2021.

| Title | Connection model | Turn on? |
|---|---|---|
| PES6, PES5 | Login service, then lobby and menu connections; the profile is chosen on one connection. INFERRED from the code; `pes-world/tests/reconnect.rs` covers PES6 in unit tests only | Yes, if the deployment serves only these. It stops a half-dead connection from locking a player out for the idle time. Not run on a client |
| PES 2013 | ACCOUNT then MENU, with a second login on MENU (INFERRED from PES 2017, same service split) | No. A later login of the same account closes any older connection that chose a profile, which may be the player's own live one |
| PES 2017 | OBSERVED: logs in on ACCOUNT, reconnects, logs in again, sets the player on MENU | No, for the same reason, and it removes the second-address refusal |
| PES 2021 | Same gate and context split as PES 2017 | No, same two reasons |

A mixed-title deployment therefore leaves it off. The cost is that a player whose
connection died without closing waits for `limits.game_idle_secs` (120 s by
default) before logging in again. If testers report that lockout on PES6 or
PES5, run those titles on their own server with the flag on. The live check is
still open (the development log).

## Cutting a release

`.github/workflows/release.yml` builds, for a pushed tag matching `v*`, the
Linux server (ubuntu-22.04, glibc 2.35), the Windows server (windows-latest)
and the client hook (x86 and x64 `dinput8.dll`, MinGW), then publishes them as
a GitHub Release with `SHA256SUMS`. The asset names are
`revoserver-<tag>-linux-x86_64.tar.gz`, `revoserver-<tag>-windows-x86_64.zip`
and `pes-dnshook-<tag>-windows.zip`, which is what `README.md` tells testers to
download.

Tag name: `v0.1.0` (the workspace version is 0.1.0).
Actions are disabled to save credits, so a tag push builds nothing until
Actions are enabled in the repository settings. With Actions on:

```sh
git tag -a v0.1.0 -m "Release 0.1.0"
git push origin v0.1.0
```

A manual run (Actions tab, Release, Run workflow) builds the same artifacts
without a release, for a trial.

Without Actions, build locally in the existing `pes-dnshook-build` image,
which has both MinGW targets installed:

```sh
# client hook, both bitnesses, with an export check (about 5 min)
tools/dnshook/build-in-docker.sh
# DLLs: target/docker/{i686,x86_64}-pc-windows-gnu/release/pes_dnshook.dll,
# to be renamed dinput8.dll as in the workflow's "Package" step

# FL27's second DLL (64-bit only). It embeds retail PES 2021's top-menu
# layout when tools/fl27-online/vendor/topModeSelectDMM.bin is present, which
# is never committed (docs/fl27-online.md)
docker run --rm -v "$PWD":/w -w /w -e CARGO_TARGET_DIR=/w/target/docker \
  --entrypoint sh pes-dnshook-build -c \
  'cargo build --release -p pes-fl27-online --target x86_64-pc-windows-gnu'
# DLL: target/docker/x86_64-pc-windows-gnu/release/pes_fl27_online.dll,
# renamed fl27-online.dll

# Linux server (this image's glibc is newer than the workflow's ubuntu-22.04,
# so a binary built here needs a host at least as new; use the tag build for
# testers' machines; take the shared cargo lock if other builds run)
docker run --rm -v "$PWD":/w -w /w -e CARGO_TARGET_DIR=/w/target/docker-linux \
  --entrypoint sh pes-dnshook-build -c 'cargo build --release -p pes-server'

# Windows server (same image, no new toolchain; a separate target directory of
# an estimated 1 to 2 GB, so only with disk to spare)
docker run --rm -v "$PWD":/w -w /w -e CARGO_TARGET_DIR=/w/target/docker-win \
  --entrypoint sh pes-dnshook-build -c \
  'cargo build --release -p pes-server --target x86_64-pc-windows-gnu'
```

The Windows server from the MinGW build was not run during this check. The
workflow builds it with the MSVC toolchain on a Windows runner, and the CI
workflow (`ci.yml`, manual) tests on Windows too.
