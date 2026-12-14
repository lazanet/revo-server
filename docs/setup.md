# Setup

How to build and run `revoserver`, and how to point a real Konami client at
it. Task-oriented; for what each title actually does once connected, read
`STATUS.md`.

## a. Build and run the server

```sh
cargo build --release -p pes-server
```

The binary is `target/release/revoserver`. It reads its configuration from
`--config <path>` (or `-c`), else `$PES_CONFIG`, else a built-in path; with no
configuration at all it serves PES6 on the ports the original service used. Three
environment variables win over the file: `PES_WORKERS`, `PES_ADVERTISE_IP`,
`PES_SIGN_OUTBOUND`, `PES_ARGON2_SLOTS`, `PES_BLOCKING_THREADS`.

Sizing is automatic: at startup the server reads its CPU and memory limits
(cgroup aware) and picks `workers`, `argon2_slots` and `blocking_threads`,
logging them on one `sizing:` line. A 1 GB, 1 vCPU VM needs no settings and
stays near 40 MB under a 300-login burst. Set a key (or `PES_WORKERS`,
`PES_ARGON2_SLOTS`, `PES_BLOCKING_THREADS`) to override; zero means auto.
Numbers (1 vCPU, 1 GB: 200 logins at 42 MB) and the open client-timeout risk are in `docs/small-vm.md`.

```sh
target/release/revoserver --config revoserver.toml
```

Running the plain binary is the simplest path for one host, and it needs no
privileged capability unless you bind `http_port` to 80 directly. For running
it as a container or under systemd instead, see `deploy/` and
`docs/operations.md`, which also cover graceful shutdown, backups, and the
health/metrics endpoints. The other Dockerfiles in this project
(`tools/dnshook/Dockerfile`, `tools/dnsshim/Dockerfile`) are cross-build
environments for those tools, not for running the server itself.

## Deploy checklist

For a public host serving every title. `deploy/README.md` has the container
details; this is the order of operations.

1. **Address.** `advertise_ip` is the public address game machines reach (or
   `"auto"`, which asks `advertise_ip_url` at start). A private address works
   only on that network.
2. **Config.** Start from `deploy/revoserver.full.toml` (every title, registered
   accounts only, hourly backups, health endpoint). Delete the `[[titles]]` you
   do not serve. Set `[web] public_url`. Leave `[web] registration = "closed"`
   to create each account by hand on `/admin/accounts/new`, or set `"open"`.
3. **Ports to open.** TCP unless noted. The server logs one `listening` line per
   port at start; those lines are the authority.

   | Ports | Used by |
   |---|---|
   | 80 | HTTP discovery, info, terms and authentication for every title (`http_port` and `asset_port`) |
   | 10881, 11881, 15010, 16001, 18001, 19501, 20010, 28010, 4010, 19010, 9010 | the gate of one title each (client constants) |
   | 15800 | PES 2015 and PES 2016 gate |
   | 10000 | PES 2017 to PES 2021 gate |
   | 20200 to 20203 | lobby, menu, account and chat, shared by every title |
   | 20881, 20080, 20443 | WE2007's gate, PES 2009's web service |
   | UDP 3478 and 3479 | STUN, for peer to peer matches |
   | UDP 31200 and 31000-31019 | PES4 and WE8 pairing and relay |
   | 443 (and 8081) | the panel behind a TLS proxy (`deploy/Caddyfile.compose`), not the server |

   Do not publish `[web] port` or `[observability] port` directly: the panel
   speaks plain HTTP and the health port is for the host. Bind the panel to
   `127.0.0.1` behind Caddy or nginx and set `secure_cookie = true` and
   `trusted_proxies` (`deploy/README.md`).
4. **Run it.** A container: `docker compose -f deploy/docker-compose.yml up -d
   --build`. A binary under systemd: `deploy/revoserver.service` (it grants
   `CAP_NET_BIND_SERVICE` for port 80 and sets the stop timeout to match
   `shutdown_grace_secs`). Plain `./revoserver --config revoserver.toml` also
   works; port 80 then needs root or `setcap cap_net_bind_service=+ep`.
5. **First admin.** There is no default account or password. Create one
   (at least 8 characters, from the environment or stdin, never an argument):

   ```sh
   PES_ADMIN_PASSWORD='a long password' revoserver --create-admin yourname --config revoserver.toml
   ```

   Run it before the first start (it writes the database directly). Then
   log in at `/login` and create players on `/admin/accounts/new`.
6. **Game files.** Put the hook DLLs from the `pes-dnshook` download where
   `[web] hook_dll_x86` and `hook_dll_x64` point (32-bit: PES5 to PES 2017;
   64-bit: PES 2018 to PES 2021). A logged-in player clicks their game's
   button on the account page and gets one zip with that game's
   `dinput8.dll`, `pes-dnshook.toml` and `README.txt` at its root; the
   downloads are not served to anonymous visitors, who are sent to `/login`.
   A zip for a game whose bitness has no DLL configured omits it and says so
   in the README.
   With `[web] fl27_dll` naming a built `fl27-online.dll`, the page also
   offers FL27: PES 2021's zip plus that DLL and a `[[load]]` entry for it
   (`docs/fl27-online.md`).
7. **Check.** `curl -fs http://127.0.0.1:9000/healthz` prints `ok` (needs
   `[observability] port`), `/readyz` prints `ready` once every listener is
   bound, the panel loads, and the log has `all services up` and
   `scheduled backups on`. Default log level is `info`: start-up and
   listener lines, warnings and errors, no per-packet lines. `RUST_LOG`
   overrides it; leave `debug` for a short investigation, and
   `/admin/server` switches it at runtime.
8. **Limits.** `[limits]` caps connections (4096 total, 64 per address), drops a
   silent game connection after 120 s and an HTTP request not completed in
   15 s, and the panel refuses request bodies over its size cap. A bad client
   costs its own connection only.
9. **Backups.** `[backup]` writes `pes-<unix-seconds>.db` into `dir` on a
   schedule, and a graceful stop writes one more. Copy `dir` and
   `pes.db.events` off the host from cron. A manual snapshot:
   `revoserver backup --config revoserver.toml`. The restore runbook is in
   `deploy/README.md`.
10. **Stop and restart.** SIGTERM (`systemctl stop`, `docker compose stop`) stops
    accepting, flushes state, writes a backup and exits in about a second with
    nobody connected. Accounts, profiles, friends and match records survive a
    restart.
11. **Upgrade.** Take `revoserver backup`, stop the server, replace the binary
    (or `git pull` and `docker compose up -d --build`), start it. Schema
    changes are additive and applied at start. To go back, stop, put the old
    binary back and restore the backup taken before the upgrade.

## Download and run (no checkout needed)

Each tagged release on GitHub carries three files and a `SHA256SUMS`:

| File | Contents |
|---|---|
| `revoserver-<tag>-linux-x86_64.tar.gz` | the server (built against glibc 2.35, so Ubuntu 22.04 or newer and comparable distributions), `revoserver.example.toml`, `README-first-steps.txt` |
| `revoserver-<tag>-windows-x86_64.zip` | `revoserver.exe`, the same example config and README |
| `pes-dnshook-<tag>-windows.zip` | the client hook as `x86/dinput8.dll` (PES 2013, PES 2017), `x64/dinput8.dll` (PES 2021) and `pes-dnshook.toml` |

Linux:

```sh
tar xzf revoserver-<tag>-linux-x86_64.tar.gz && cd revoserver-<tag>-linux-x86_64
cp revoserver.example.toml revoserver.toml      # set advertise_ip, enable your titles
./revoserver --config revoserver.toml
```

Windows (PowerShell):

```powershell
Expand-Archive revoserver-<tag>-windows-x86_64.zip .
cd revoserver-<tag>-windows-x86_64
copy revoserver.example.toml revoserver.toml
.\revoserver.exe --config revoserver.toml
```

Then put the hook next to the game executable as described in section b.
Check downloads with `sha256sum -c SHA256SUMS` (Linux) or `Get-FileHash`
(Windows).

Build status badge (Markdown):

```
[![CI](https://github.com/lazanet/revo-server/actions/workflows/ci.yml/badge.svg)](https://github.com/lazanet/revo-server/actions/workflows/ci.yml)
```

### A minimal multi-title config

An example set on one host, in release order: PES5, WE9, PES6, PES 2009,
PES 2013, PES 2015, PES 2016, PES 2017 and PES 2021 (the server serves PES4 to
PES 2021; add the others the same way). Titles that dial one gate
port (PES 2015 and PES 2016; PES 2017 to PES 2021) list the same `gate`, and
every title is given the same service ports.

```toml
# Reachable from wherever the game client runs. 127.0.0.1 only works when the
# client is on this same host. "auto" asks advertise_ip_url (default
# http://api.ipify.org, any URL answering with the caller's address as text)
# at start, retrying until it answers.
advertise_ip = "203.0.113.7"

# Durable state: PES 2013 players, friends, communities, settings, match
# records. Empty loses everything on restart.
database = "pes.db"

# Which player each Steam id owns, for PES 2017 and PES 2021. Empty loses
# every account on restart.
accounts_file = "pes-accounts.tsv"

# HTTP discovery service every 2010+ (key-value) title posts to. The client
# looks up its gate host and posts to port 80 by default, which needs root to
# bind directly; 8080 here and a dnshook port move (below) avoids that.
http_port = 8080

# HTTP endpoints PES 2021 fetches out of band (CMD_GET_URLLIST): Steam
# authentication, live data, relay/TURN list. Bound whenever PES 2017 or PES
# 2021 is configured. Default is 5000; moved here so it doesn't collide with
# anything else this deployment serves.
asset_port = 5001

# Every title is given the same four service ports: lobby 20200, menu 20201,
# account 20202, chat 20203. The gate tells each client the ports of its own
# title, so the numbers are this deployment's choice. A service port given to
# several titles is bound once, and each connection is served as the title its
# first frame names, or as the title of the gate the same address dialled
# (docs/networking.md, "One service port for several titles").
[[titles]]
title = "pes5"
# Gate 16001 is the default.
ports = { account = 20202, menu = 20201, lobby = 20200 }

[[titles]]
title = "we9"
# Gate 18001 is the default.
ports = { account = 20202, menu = 20201, lobby = 20200 }

[[titles]]
title = "pes6"
# Only the gate port (10881) is fixed by the game; the gate hands out the rest.
ports = { gate = 10881, account = 20202, menu = 20201, lobby = 20200 }

[[titles]]
title = "pes2009"
# Gate 20010 is the default. Its web service (80 and 443 on the client's side)
# is moved to the own ports.
ports = { account = 20202, menu = 20201, lobby = 20200 }
own_ports = { http = 20080, https = 20443 }

[[titles]]
title = "pes2013"
# The gate port (15010) is a client constant and cannot be moved.
ports = { gate = 15010, account = 20202, menu = 20201, chat = 20203 }
# Off by default because the per-entry index spelling in CMD_GET_SVRLIST is
# inferred, not confirmed; turn on once you trust these addresses.
serve_server_list = true

# PES 2015 and PES 2016 both dial TCP 15800: the same gate port in both entries.
[[titles]]
title = "pes2015"
ports = { gate = 15800, account = 20202, menu = 20201, chat = 20203 }
serve_server_list = true
gate_default = true

[[titles]]
title = "pes2016"
ports = { gate = 15800, account = 20202, menu = 20201, chat = 20203 }
serve_server_list = true

# PES 2017 to PES 2021 all dial TCP 10000 and put gate, account and menu on it,
# so they need no service ports. Give them the same gate port and the server
# binds it once and identifies the title of each connection (see
# docs/networking.md). gate_default names the title used when it cannot tell.
[[titles]]
title = "pes2017"
ports = { gate = 10000 }
serve_server_list = true

[[titles]]
title = "pes2021"
ports = { gate = 10000 }
serve_server_list = true
gate_default = true
```

To turn a title off and keep its entry, add `enabled = false` to it. The title
is then not served, and the panel stops naming it, in its games lines, menus
and game choices. WE2007 is served beside PES6 without an entry of its own; an
entry `title = "we2007"` with `enabled = false` turns it off too:

```toml
[[titles]]
title = "we2007"
enabled = false
```

Ports that must be reachable from wherever the client runs, for this example:

| Port | Protocol | For |
|---|---|---|
| 16001 | TCP | PES5's gate |
| 18001 | TCP | WE9's gate |
| 10881 | TCP | PES6's gate |
| 20010 | TCP | PES 2009's gate |
| 15010 | TCP | PES 2013's gate |
| 15800 | TCP | the gate of PES 2015 and PES 2016 (one listener, titles told apart per connection) |
| 10000 | TCP | the gate of PES 2017 to PES 2021, which also carries their account and menu (one listener, titles told apart per connection) |
| 20200-20203 | TCP | lobby, menu, account and chat of every title above except PES 2017 to PES 2021 (one listener each, titles told apart per connection) |
| 20080, 20443 | TCP (HTTP) | PES 2009's web service |
| 80 | TCP (HTTP) | with `http_port = 80` and `asset_port = 80`, every title's HTTP on the one port; otherwise `http_port` (8080 above) and `asset_port` (5001) |
| 8090 | TCP (HTTP) | account panel (`[web] port`; put a TLS proxy in front, `deploy/README.md`) |

Titles that keep ports of their own (the old per-title defaults still work) add
four to six ports each. `docs/networking.md` has the full table for every
title, 20 TCP ports in all.

STUN is optional and separate: set `stun_port` (e.g. `3478`) in the config;
the server also answers on the next port (3479) for the NAT tests PES6 runs
before going online (`stun_alternate` moves or, with `"none"`, removes it).
`revoserver` binds and answers STUN itself in the same process - there is no
separate STUN binary to run. If you turn it on, UDP 3478 and 3479 both need to
be reachable, and the client's
STUN hostnames need to be redirected at this server the same way the gate
hostnames are (see below). Every title in this family plays peer to peer over
UDP ports the two clients negotiate at match time, which no firewall rule
here can predict in advance; that traffic is direct between the two clients
unless `pes-relay` is configured (out of scope here - see `pes_world::model`
`RelayPolicy` and `crates/pes-relay`).

### Deploying on a host that owns 80 and 443

`deploy/revoserver.shared-host.toml` serves every title without binding 80 or
443. The host's Caddy (`deploy/Caddyfile.site-snippet`) serves the panel at
https://revo.example.com (127.0.0.1:18081), forwards plain port 80 for the
game host names to the HTTP listener on 127.0.0.1:18080 (`http_bind`, with
`http_port = 80` still the port clients are told) by Host header, and
adds the client's address in `X-Forwarded-For`, which the game HTTP listener
believes from `[web] trusted_proxies`. The downloaded `pes-dnshook.toml`
moves no key-value title's port 80. It moves the fixed-binary in-game
browser's 80 to 8081 (Caddy, ranking pages only) and PES 2009's 443 to 20443
(the hook strips it to plain HTTP, which a TLS Caddy cannot serve). Run it
with `deploy/docker-compose.prebuilt.yml` and a prebuilt `revo-server` image.
Open TCP 8081, 9010, 10000, 10881, 11881, 15010, 15800, 16001, 18001, 19010,
19501, 20010, 20200-20203, 20443, 20881, 28010, 3480, 4010 and UDP 3478, 3479,
3480, 31000-31019, 31200, 32000-32049, 41000-41049.

## b. Configure a client: `tools/dnshook`

`tools/dnshook` is a proxy DLL loaded into the game's own process; it answers
the game's own name lookups, so no `/etc/hosts` edit and no changes to the
host machine. Full detail in `tools/dnshook/README.md`; the essentials:

### Build

```sh
sudo apt install mingw-w64
rustup target add x86_64-pc-windows-gnu i686-pc-windows-gnu

cargo build --release -p pes-dnshook --target x86_64-pc-windows-gnu   # PES 2021 (PE32+)
cargo build --release -p pes-dnshook --target i686-pc-windows-gnu     # PES 2013, PES 2017 (PE32)
```

### Install

```sh
cp target/x86_64-pc-windows-gnu/release/pes_dnshook.dll "$GAME_DIR/dinput8.dll"
cp tools/dnshook/pes-dnshook.toml "$GAME_DIR/"
```

`dinput8.dll` is the only export name this DLL fully covers; see
`tools/dnshook/README.md` for why, and for loading it on Linux.

### PES4

PES4 has no server hostname, so it has no `[[server]]` block. When the server
runs `[pes4]`, the same zip holds a `PES4/` folder with `dinput8.dll` and a
`pes-dnshook.toml` made for that account. Copy both next to `PES4.exe` and
start PES4 as usual. Host or join a match on the panel's PES4 page; the game
reads its role, code and pairing service from the panel by itself. Download the
files again if you reset your seat. For a hand-written setup, the `[pes4]` table
takes the seat address shown under "Advanced" on that page
(`tools/pes4/pes-dnshook.toml.example`).

### Hosts file, per game: the account page

The only supported way to connect is the DLL and `pes-dnshook.toml` zip on a
logged-in player's account page. Below it, a collapsed "Alternative: hosts file
(unsupported)" section lists, per served title, the hosts-file lines (this
server's address, `advertise_ip`, then each host name) from the same plan as
the downloadable `pes-dnshook.toml`, and which titles need the DLL anyway
(moved ports, TLS stripped, a registry answer, a non-Steam login). `/connect`
and `/connect/<title>` redirect to `/login`. There are no setup scripts.
`PES_BUILD_ID` set at build time
names the build on `/status`; without it the short git commit is used.

### One `[[server]]` block per game

The account page's per-game download buttons generate this file with a
section for every game, commented out for games the server does not run and
for CD keys the player has not linked. Each game's CD key row, its registry
paths and the values written are the `[[cd_keys]]` entries in
`revoserver.toml`: `%CD_KEY%` is replaced with the key exactly as typed, and
`%GAME_DIR%` / `%GAME_DRIVE%` are filled in by the hook. Written by hand, matching the
config above (`advertise_ip = 203.0.113.7`, `http_port = 8080`,
`asset_port = 5001`, PES 2013 on its `own_ports`):

```toml
# PES5, WE9 and WE9 LE have no server hostname to redirect: the player types
# the server's address in the game's Direct IP screen. They still use the hook
# for their CD key (see the per-game notes).

# PES6 and WE2007 hard-code the same gate host, so each entry names its game.
[[server]]
hosts = ["pes6gate-ec.winning-eleven.net"]
exe = ["PES6.exe"]
to = "203.0.113.7"

[[server]]
hosts = ["pes6gate-ec.winning-eleven.net"]
exe = ["WE2007.exe"]
to = "203.0.113.7"

# PES 2009. Its web host is HTTPS on 443; tls = "strip" sends it as plain HTTP
# to the server's own web port.
[[server]]
hosts = ["pes09pcgate-e.winning-eleven.net", "pes2009web.winning-eleven.net"]
to = "203.0.113.7"
tls = "strip"
ports = { 80 = 20080, 443 = 20443 }

# PES 2013. The client asks for TLS on every request whose URL port is not 80
# (docs/pes2013-bringup.md), so with the asset service on 5001 it needs
# tls = "strip" and the 5001 move below. A deployment that sets
# asset_port = 80 needs neither: see "Hosts-only PES 2013" below.
[[server]]
hosts = [
    "pes13-pc-gate.winning-eleven.net",
    "pes13pcstun-e.winning-eleven.net",
    "ntl.konamionline.com",
    "info.service.konamionline.com",
]
to = "203.0.113.7"
tls = "strip"
ports = { 15010 = 25010, 28011 = 38011, 28012 = 38012, 5001 = 25001, 80 = 8080 }

# PES 2014. Gate port 9010 is the client's own (docs/pes2014-bringup.md), so
# it needs no move unless this server runs it elsewhere; the info and GateInfo
# fetches are plain HTTP on 80.
[[server]]
hosts = [
    "pes14-pc-gate.winning-eleven.net",
    "pes14pcstun-e.winning-eleven.net",
    "ntl.konamionline.com",
    "info.service.konamionline.com",
]
to = "203.0.113.7"
tls = "strip"
ports = { 80 = 8080 }
exe = ["pes2014.exe"]

# PES 2014's executable has no code that sets the five bytes its menu builder
# reads to offer the online modes (docs/pes2014-bringup.md); the hook writes
# them once the system object exists, after checking the build.
[[memory_write]]
exe = "pes2014.exe"
pointer = 0x2101e98
offset = 0x3c
bytes = [1, 1, 1, 1, 1]
verify_address = 0x851010
verify = "558bec83ec1853568bf1578975f4e8"
note = "PES 2014 online menu flags"

# PES 2017 to PES 2021. Single gate host each; the client reconnects to the
# same port for every context, and every title keeps its own gate port (10000),
# so there is nothing to move. ntl.service.konami.net (its network test and info
# fetches) is left resolving normally: it isn't part of the multiplayer path.
[[server]]
hosts = ["pes17-pc-gate.cs.konami.net"]
to = "203.0.113.7"

[[server]]
hosts = ["pes21-x64-gate.cs.konami.net"]
to = "203.0.113.7"

# STUN, only if stun_port is turned on above. Left at "system" (unredirected)
# otherwise, since a client that never resolves this host still plays if it
# has another way to learn its address; PES 2013's own capture corpus used a
# public STUN server this way.
[[server]]
hosts = ["pes7stun-e.winning-eleven.net", "pes13pcstun-e.winning-eleven.net", "pes17-pc-stun.cs.konami.net", "pes21-x64-stun.cs.konami.net"]
to = "203.0.113.7"
```

### Hosts-only PES 2013 (OBSERVED on a client with the asset service reached on port 80; the server cannot yet bind it there by itself)

PES 2013 sets INTERNET_FLAG_SECURE only when the advertised URL's port is not
80. With `asset_port = 80` the server advertises port 80 and a player needs
nothing but the five host names pointed at the server (hosts file or
`dnshook` name resolution only), the PES 2013 1.04 patch, and the gate,
account and menu ports at the client's defaults (15010, 28011, 28012): no
certificate, no `tls`, no executable patch. Ports below 1024 need the right to
bind them on the server. Port 80 is then used by the asset service, so the web
panel moves elsewhere.

`tls = "strip"` sends what would have been HTTPS as plain HTTP to the same
host and port, so the server needs no certificate; `tls = "skip-verify"` is
the alternative when a TLS front is in front of the server instead (see
`tools/tls-front/`).

## c. Per-game notes

What each game needs from its configuration on the player's side.

- **PES5, WE9 and WE9 LE** connect by the address typed into the game's
  Direct IP screen, so the hook only supplies their CD key. Each has its own
  key, under `HKEY_LOCAL_MACHINE\SOFTWARE\KONAMIPES5\PES5`,
  `...\KONAMIWE9` and `...\KONAMI\WE9LEK` respectively. PES5 checks the code
  itself before it lets the cursor reach Connect. No PES5 client has logged in
  to this server yet through this path; see `STATUS.md`.
- **PES6 and WE2007** read their CD key from
  `HKEY_LOCAL_MACHINE\SOFTWARE\KONAMIPES6\PES6` and
  `...\KONAMIWEXU\WEXU`. The generated `pes-dnshook.toml` answers both, along
  with `installdir` for wherever the game folder is, so no installer is needed.
- **PES 2009** speaks PES6's protocol, and two retail clients have played a
  match against this server (the development log).
  Like PES 2013 it needs `code` (the serial with its dashes), `installdir` and
  `version` under `HKEY_LOCAL_MACHINE\SOFTWARE\KONAMI\PES2009` to start;
  linking its CD key on the account page puts them in the download.
- **PES 2013** is not a Steam title. It needs three registry values before it
  will start at all, under `HKEY_LOCAL_MACHINE\SOFTWARE\KONAMI\PES2013`
  (`Wow6432Node` in the path is optional and means the same key): `code`,
  `installdir`, `version`. Linking the CD key on the account page puts all
  three in the download's `pes-dnshook.toml`, answered by the hook with no
  installer and no administrator account. A real install's own `version`
  shows through. The server side can read the community Group Completion
  pages' team lists out of an install it can see: `[pes2013] game_dir =
  "/path/to/Pro Evolution Soccer 2013"` (the directory holding `img/`).
  Nothing is copied out of it; without it those pages show the client's own
  "Unable to access database.".
  PES 2011's Master League Online market rates and prices each player from
  the install's player table when `[pes2011] game_dir = "/path/to/PES2011/app"`
  (the directory holding `img/`) is set; without it every player is rated 70
  and priced alike. Under Docker the install is a read-only bind mount and
  the path is the one inside the container.
  PES 2012's market does the same with `[pes2012] game_dir =
  "/path/to/PES2012/app"` (its Sign Player list takes each row's rating from
  the client's own database; the setting makes the price and the `overall`
  the server sends follow the rating).
  The panel names a Master League squad's players from the same player table
  for PES 2011, PES 2012 and PES 2013 (`[pes2013] game_dir` also gives PES 2013
  its names); without the setting it shows the ids. PES 2014's names come from
  `[pes2014] game_dir = "/path/to/PES2014"` (the directory holding `Data/`;
  it reads `Data/dt10.cpk`). The same setting makes PES 2014's Master League
  squads, market list and team search come from that install's own database;
  without it they use PES 2013's rosters, 3,292 of whose player ids PES 2014
  lacks.
  PES 2015 to PES 2020 myClub builds its cards, managers and agent market
  from the install named by `[myclub] pes2015_game_dir` ... `pes2020_game_dir`
  (the directory holding `Data/`; PES 2015 reads `Data/dt10.cpk` and the pack
  `download/DpFileList.bin` lists, PES 2016 `Data/dt10_win.cpk`). The files
  are read when the title's first client connects and nothing is copied out;
  without the key that title's myClub lists are empty. A server that cannot
  hold a full install uses `pesNNNN_pesdb_dir` instead, naming the small
  directory `revoserver --extract-gamedata pesNNNN <install> <out>` wrote
  (under 2 MB a title; see docs/admin.md, "myClub game data on a small
  server").
  `[pes2013] phantom_session_members = true` is a test aid only: each
  community Inter Community Match session lists one phantom member, so one
  console per community can start one.
- **PES 2017 and PES 2021** authenticate on the player's SteamID64; see
  section d. PES 2021 must have been started through Steam at least once per
  Steam account, signed in, before it goes past its first-run screens.

### CD keys on the account page, per title

Linking a key on the account page puts it in the downloaded
`pes-dnshook.toml` as the `code` of the title's registry key, with `installdir`
(and `installfrom` or `version` where the installer writes them), so no
installer and no administrator account is needed. Grades: READ is from the
installer's own log or the client, OBSERVED is from a registry or config on a
machine that runs the game, INFERRED is neither. The format check is
format-only (CHOSEN) except for PES5, whose own code check the panel runs; a
key of the right shape that the game rejects is stored and the game says so.

| Title | Registry key (HKLM) | Format stored | Grade |
|---|---|---|---|
| PES5 | `SOFTWARE\KONAMIPES5\PES5` (`P5OS` on some builds) | 20 of A-Z0-9, no dashes, PES5 check | OBSERVED (key and hook log) |
| WE9 | `SOFTWARE\KONAMIWE9` and `...\WE9` | 20 of A-Z0-9, no dashes | INFERRED (PES5's layout) |
| WE9 LE | `SOFTWARE\KONAMI\WE9LEK` | 20 of A-Z0-9, no dashes | INFERRED |
| PES6 | `SOFTWARE\KONAMIPES6\PES6` (patch: `SHJS`) | 20 of A-Z0-9, no dashes | OBSERVED |
| WE2007 | `SOFTWARE\KONAMIWEXU\WEXU` | 20 of A-Z0-9, no dashes | INFERRED |
| PES 2008 | `SOFTWARE\KONAMI\PES2008` | 20 of A-Z0-9, no dashes | OBSERVED |
| PES 2009 to 2012 | `SOFTWARE\KONAMI\PES2009` ... `PES2012` | five groups of four, dashes | OBSERVED |
| PES 2013 | `SOFTWARE\KONAMI\PES2013` | five groups of four, dashes | OBSERVED (the install's `.reg` fix) |
| PES 2014 | `SOFTWARE\KONAMI\PES2014` | five groups of four, dashes | READ (installer MSI log) and OBSERVED (working config) |
| PES4 / WE8 | `SOFTWARE\KONAMI\PES4` | none | OBSERVED: the game has no serial, only `installdir` and `lang_*` |
| PES 2015, PES 2016 | none claimed | none | INFERRED: Steam titles on PC with a Steam activation key, no install read here; linked by SteamID64, no server yet (seam: executable name and Steam API entry point unread) |
| PES 2017 to 2021 | none | none | N/A: Steam titles, linked by SteamID64 |

PES 2014 has no server here yet, so its row always shows and its section is
always live; the title is not in `Title::ALL`, and its gate is a named seam
until the client's names and ports are read. WE8 is a seam for the key: no
WE8 install or log has been read, so no key path is claimed for it.


## d. The account panel

One account table serves every title: `[auth]` and `[web]` in
`revoserver.toml` (see the shipped example). It shares `database`, so it
needs nothing extra to keep running restart to restart beyond what a
key-value deployment already wants for its own players.

**Enabling it** is one line:

```toml
[web]
port = 8090      # not http_port: both cannot bind the same port
```

**The first admin** has to be made from the command line, because the admin
panel needs an admin to reach it:

```sh
PES_ADMIN_PASSWORD=something-long revoserver --create-admin root --config revoserver.toml
```

This registers the account if it does not exist yet and grants it the admin
flag either way, against the same `database` the server itself would open. It
exits without starting any service. Leave `$PES_ADMIN_PASSWORD` unset and it
is read from a line on stdin instead.

**Device registration** (PES 2017 to PES 2021 and FL27). The panel host also
answers `/launcher/register/start`, `/launcher/register/poll` and
`/launcher/status`, which a client's hook calls to bind a signing key to a Steam
id (`docs/admin.md`, "Signed login"). They need a TLS proxy in front of the
panel, like the rest of the panel. `[launcher] status_endpoint = false` turns off
`/launcher/status` (it answers 404), which otherwise tells anyone who asks whether
a Steam id has an account.

**Auth mode.** `auth.mode = "open"`` (the default) is what every title here
did before this panel existed: a credential nobody has seen gets a fresh
account on the spot. `"registered"` refuses one instead, so only a credential
a player linked through their own account page, or an admin linked by hand
from the account panel, may log in - a banned account is refused either way.

**The game password.** Every account has one, separate from the website
password that logs into `/account`: a server-generated, 8-character string
(lowercase letters and digits, minus a few that look alike) shown on the
account page next to a "Regenerate" button. PES6/WE2007 and PES 2013 both
authenticate on this instead of the website password, so a game credential
that leaks - a screenshot, a support ticket, a CD key shared with a friend -
never exposes the password that also guards the account panel. Regenerating
it recomputes a linked PES6/WE2007 digest on the spot (the player has to
retype the new password in the client to match) and changes what PES 2013
checks the next time that player logs in there.

**Logging into each game**, once registered on the account page (`/account`):

- **PES5, WE9 and WE9 LE** - like PES6: link the game's own CD key on the
  account page, then log in with the website username and the game password.
  The login digest is PES6's, **chosen**: no client of these games has
  confirmed it.
- **PES6 / WE2007** - each has its own CD key row on the account page, which
  takes only the 20-character CD key entered at install, and stores the token
  the client sends for it and the account's game password: `MD5(cd key padded
  to 36 bytes || game password)`, Blowfish-encrypted as the whole login is
  (observed, from a real PES6 login). The key is stored as the game has it,
  20 letters and digits without dashes; dashes, spaces and lower case typed
  on the page are normalised away, and anything else is refused. In game, the login screen asks only for the password: type
  the game password shown on the account page. Changing the *website* password no longer touches this at
  all; only regenerating the game password does.
- **PES 2008** - its login carries the CD key and nothing else, so a key
  that several copies share cannot pick an account. The PES 2008 download
  therefore writes the account's private token (20 letters and digits,
  made on first download) as the game's `code` value in place of a CD key;
  the client sends it in the key field of `0x3003` and the server resolves
  the account from it. A copy with no token still logs in by its linked key.
  "Reset PES 2008 token" on the account page retires the token in every
  earlier download. The token is a bearer secret (**chosen**): whoever holds
  the files plays as the account.
- **PES 2009** - the GAME ID is the website username and its password the
  account's game password. The client sends `auth.php` the MD5 of the
  password, which is checked against the stored game password; an unknown
  GAME ID is registered in open mode. The game server's own `0x3003` is not
  read through yet, so `auth.mode = "registered"` does not check that packet.
- **PES 2013** - the Konami ID *is* the website username, and its password
  *is* the account's game password, not its website password:
  `/pes2013/gameid_auth` resolves `konami_id` as a username and checks
  `passwd` against `game_password`. In `auth.mode = "open"` an unrecognised
  Konami ID auto-registers an account under that username with the typed
  password as its game password - **chosen**, the simplest coherent option:
  the website password is left unset, and such an account reaches `/account`
  only through an admin's own password reset (`revoserver --create-admin`
  grants the admin flag; the admin panel's "Reset password" form on that
  account's page sets one from there). An account that linked PES 2013
  before this scheme existed, with no game password yet, has its website
  password checked once more as a bridge: a login that verifies against it
  is captured as the account's game password on the spot, so nothing breaks
  and every later login checks the game password like any other account's. A
  `konami-id` credential row set the old way (before either scheme existed)
  keeps resolving.
- **PES 2017 / PES 2021** - these titles authenticate on their SteamID64.
  Under `[web] steam_verify = "openid"` (the default) the account page has a
  "Sign in through Steam" button: the player signs in on Steam's own site
  (its OpenID 2.0 provider), and the id is linked only once Steam confirms
  the sign-in. Steam returns the browser to `[web] public_url` (unset:
  `http://<advertise_ip>:<port>`), which must therefore be the address
  players actually open the panel at. The other modes keep one text box that accepts a bare SteamID64, a
  `steamcommunity.com/profiles/<id>` link, a `steamcommunity.com/id/<vanity>`
  link, or a bare profile name - the last two are resolved to a SteamID64
  through Steam's own public `?xml=1` profile document before linking -
  checked as follows: `"none"` takes it unchecked, `"exists"` refuses an id
  with no public Steam profile behind it and records the profile's persona
  name, and `"profile_code"` additionally makes the player place a
  short-lived code somewhere Steam shows it back (their profile name or
  summary) before it links. A SteamID64 already linked to another account is
  refused, not reassigned. Downloading the game files below (once linked)
  sets this SteamID64 in the generated config, so PES 2017/2021 report the
  right account without touching Steam's own sign-in.

**Downloading the game files.** The account page lists one button per game
this deployment serves, each a zip at `/account/download/<title>` (for example
`/account/download/pes2013`). The zip holds, at its root, that game's
`dinput8.dll`, the combined `pes-dnshook.toml`, and a `README.txt` telling the
player to extract them into the folder that holds the game's `.exe`. The
toml is generated from this deployment's own configuration (`advertise_ip`,
`own_ports`, whether `stun_port` is on, and - for PES 2017/2021 - the
account's linked SteamID64) and is the same for every game, because its
`[[server]]` entries are each scoped with `exe` (see `tools/dnshook/README.md`)
to the one game they belong to. The DLL's bitness follows the game: the
32-bit one serves PES5 to PES 2017 (PES5, WE9 and WE9 LE use it for their CD
key, and their README gives the Direct IP address), the 64-bit one PES 2018
to PES 2021 (see `tools/dnshook/README.md`'s "Building" section for why the
split exists). Each DLL comes from `[web] hook_dll_x86` / `hook_dll_x64` in
`revoserver.toml` - paths to a DLL already built with
`cargo build --release -p pes-dnshook --target i686-pc-windows-gnu` (32-bit)
or `x86_64-pc-windows-gnu` (64-bit); a bitness left unset or unreadable
leaves `dinput8.dll` out of that game's zip, and its README tells the player
to ask the server operator. PES4 has its own button when enabled. The admin panel offers the analogous thing for the whole
server: `/admin/config` downloads the running configuration as TOML, with
`auth.steam_api_key` (and anything else added later that is a credential
rather than a choice) shown as `<set>` instead of its real value.

The admin panel (`/admin`, for an account with the flag) lists and searches
every account, and a per-account page bans/unbans (with a reason), resets a
password, grants or revokes the admin flag, toggles the relay opt-in, links
or unlinks a SteamID64 by hand, and deletes a player profile. It does not
show who is online yet - that needs a query into the running lobby this
panel has no bridge to, named as a seam rather than faked.

## e. Announcements

Admin-only (needs the same account panel as above, `[web] port` set and an
admin account made with `--create-admin`): `/admin/announcements` edits what
players see, stored in the database (`config.database`) and read fresh on
every request, so a change takes effect without restarting the server.

- **EULA / terms notice.** One plain-text field, a blank line between
  paragraphs. Rendered to HTML for a browser (the Steam overlay's EULA view)
  and to padded, NUL-terminated plain text for the game itself (PES
  2017/2021/2013 all fetch the same `/eula/*` paths over HTTP; see
  `pes_service_gate::assets`). Until this is saved once, a deployment's
  `[pes2021] notice_html` (or the built-in default notice) keeps answering
  exactly as before this page existed.
- **Lobby greeting.** Title, introduction and info text for PES 2010-2013's
  lobby (`CMD_GET_LOBBYINFO`). PES 2017/2021 are not wired to this field:
  nothing establishes what those titles' own reply to that command should
  carry, so it is left alone rather than guessed at.
- **News.** Add, edit, delete and reorder items (title, body, an optional
  date). One list feeds three different wire shapes: PES6/WE2007's news
  service, the key-value titles' information list
  (`CMD_GET_INFORMATIONLIST`), and PES 2021/2017's online news
  (`CMD_GET_DMM_ONLINE_NEWS`, the top item only - that reply carries a single
  record, not a list). The key-value titles' other announcement list
  (`CMD_GET_GLOBALINFOTITLELIST`/`CMD_GET_TOPINFOLIST`/`CMD_GET_PRETOPINFOLIST`)
  is not fed from here: no capture or decompile establishes what an entry in
  it looks like, so it stays at its existing empty-but-well-formed default.

## f. Client notes

- **The hook on Linux.** Where the built-in `dinput8` loads ahead of one in
  the game directory, the library must be set as a native override of
  `dinput8` (see `tools/dnshook/README.md`). Players on Windows do not need it.
- **Two clients on one computer** need a different Steam id each (PES 2017 and
  PES 2021): `DNSHOOK_STEAM_ID=<other id>` (wins over the config's `steam_id`)
  makes that instance's client report a different Steam id, so the server sees
  two players instead of one twice. A match between two clients needs two
  networks or the relay.
- **A copy of the game that does not run under Steam** (PES 2017 to PES 2021)
  logs in as the account's linked Steam id: link Steam on `/account` and
  download the game's files; the zip's `pes-dnshook.toml` already has
  `steam_id` and `steam_secret`. Works in open and linked mode; see
  `docs/admin.md`.
- **PES 2017's** "network service terminated" message looked like a sunset
  check but was actually `tools/dnshook` failing to redirect `gethostbyname`,
  which `PES2017.exe` imports by ordinal with no name in its import table at
  all; that is fixed in the hook itself (`tools/dnshook/src/hook.rs`).
