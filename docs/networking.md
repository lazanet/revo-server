<!-- Ports and reachability, gathered from crates/pes-server/src/config.rs
     (TitleSpec, RelayConfig, WebConfig), crates/pes-stun/src/server.rs and
     docs/setup.md, which already tabulates most of this for its example
     deployment. This file is the operator-facing reference; docs/setup.md
     stays the walkthrough. -->
# Networking: what to open, and how to check it from outside

Every port below is what a **client** needs to reach. Nothing here is a
server-to-server port; this family has none.

## TCP ports

All game traffic in this family - gate, account, menu, lobby, chat - is TCP.
A client hard-codes its gate port and nothing else: the server list the gate
answers names every other port. So a deployment needs one gate per title (or
per group of titles that tell themselves apart per connection) and **one set of
four service ports for every title**.

The full configuration (`deploy/revoserver.full.toml`) is this table,
20 TCP ports for 19 titles:

| Port | Role | Titles |
|---|---|---|
| 10881 | gate | PES6 |
| 20881 | gate (own port, moved to by the hook) | WE2007 |
| 16001 | gate | PES5 |
| 18001 | gate | WE9 |
| 19501 | gate | WE9 LE |
| 11881 | gate | PES 2008 |
| 20010 | gate | PES 2009 |
| 28010 | gate | PES 2010 |
| 4010 | gate | PES 2011 |
| 19010 | gate | PES 2012 |
| 15010 | gate | PES 2013 |
| 9010 | gate | PES 2014 |
| 15800 | gate | PES 2015, PES 2016 (identified per connection) |
| 10000 | gate, account, menu | PES 2017, PES 2018, PES 2019, PES 2020, PES 2021 (identified per connection) |
| 20200 | lobby | every title below 10000 that has one |
| 20201 | menu | every title below 10000 |
| 20202 | account | every title below 10000 |
| 20203 | chat | PES 2010 to PES 2016 |
| 20080, 20443 | PES 2009's web service (own ports) | PES 2009 |

That is 13 gates + 1 own gate + 4 shared service ports + 2 own web ports = 20.
HTTP (80, one listener for every title), STUN (UDP 3478/3479), the panel and
the PES4 pairing service are on top of it. Before this, the same deployment
bound about 80 TCP ports, four to six per title.

What fixes the numbers: the gate ports are the clients' (PES6 and WE2007 both
dial 10881, hence the second one). The service ports are CHOSEN: the gate tells
each client the ports of its own title, and giving titles the same number in
`[[titles]] ports` is the whole configuration.

PES 2017 to PES 2021 need no service port of their own. Their server list names
GATE, ACCOUNT and MENU on the gate's port and the client reconnects there
(OBSERVED, `docs/pes2021-gate-sequence.md`); `matching` has no profile in any
title, so no port is bound for it.

## One service port for several titles

Account, menu, lobby and chat ports are shared the way gate ports are: giving
two titles the same number for the same role binds it once
(`Config::shared_services`) and the listener serves each connection as its own
title. Two titles on one port for different roles, a title's service port on
another's gate, and an `own_ports` port are still refused at start-up.

Evidence, strongest first (`pes_service_gate::service_detect`). It reads the
connection's first frame without consuming it. Clients are taken to send
first: OBSERVED for the key-value gate and account connections, INFERRED for
the fixed-binary services, which answer requests
and are not known to greet. A client that waited for the server is handed to the default
title after `peek_secs` (3).

1. **The framing key.** The fixed-binary titles (PES5, WE9, WE9 LE, PES6,
   WE2007, PES 2008, PES 2009) frame with XOR key `a6 77 95 7c`, every
   key-value title (PES 2010 to PES 2021) with `5b 9f 2e 64`. Both carry an MD5
   digest, so only the right key decodes a frame; a frame under the wrong key
   fails its digest (`pes_proto::identify`). This is why the two eras can share
   a port: the listener does not need separate sets, it reads the key.
2. **The body format**, inside a key-value frame: ASCII `key=value` text
   (PES 2010 to PES 2013), an inflated JSON object (PES 2014), MessagePack (PES
   2015 to PES 2021) (`BodyFormat::of`; READ from the clients, OBSERVED for
   2014 to 2021). PES 2014 is the only JSON title, so its frame names it.
3. **The gate the same address dialled.** Every gate port belongs to one title
   (or to a group that identifies its own connections), and each connection to
   one is noted against its address (`Source::Gate`, `session_secs`). What the
   frame leaves open is decided by it: PES5 or WE9 or WE9 LE or PES6 or WE2007
   or PES 2008 or PES 2009 (no field in the first requests names the game; the
   login credential is a hash of the CD key), PES 2010 to PES 2013, and PES
   2015 or PES 2016. Each connection identified this way refreshes the note,
   so a long session keeps it.
4. **A default**, logged as a warning with the reason: the title flagged
   `gate_default` if it is among the frame's candidates, else the first listed
   of them.

The limit is the one the shared gates have. Two players on one address playing
two titles of the same set (PES5 and PES6, say) connect within `adjacent_secs`
of each other's gate connection often enough that a service connection cannot
be told from either: it is a race and takes the address's most recent title.
Notes end with their connections (`closed_grace_secs`, 120, CHOSEN), so a game
that has exited does not count. Players on different
addresses, and players on one address playing titles of different eras or
different body formats, are told apart exactly. `[gate_detect]` tunes the
windows; every value is CHOSEN.

Observed on retail clients (2026-10-31, full layout): PES6 with PES 2013, PES
2014 with PES 2016, and PES 2012 with PES 2013 each ran together on 20200 to
20203. Every service connection was logged with its title and basis (`Session`
for the key-value and fixed-binary frames that follow a gate connection,
`Frame` for PES 2014's JSON). PES 2012 and PES 2013 from one source address
were the race described above: the PES 2013 login was served as PES 2012 (the
default, before notes ended with their connections and an ambiguous address took
its most recent title). With a distinct source address per client (dnshook `bind_ip`) both
were identified correctly. PES6 with a key-value title that has chat on 20203
and no WE2007 entry used to stop at start-up on 20203 (the implicit WE2007
login bound it a second time); the implicit login is now skipped when a
listener already holds the port.

## One gate port for several titles

PES 2015 and PES 2016 both dial TCP 15800. PES 2017 to PES 2021 all dial 10000.
Inside each group the frame, XOR key, Blowfish key and MessagePack body are the
same, so the cipher cannot tell the games apart. List every title of a group
with the same `gate` port; the server binds that port once
(`Config::shared_gates`) and identifies the title of each connection. Two
titles outside a group on one gate port are still refused at start-up.

Evidence, strongest first (`pes_service_gate::gate_detect`):

1. **The first request on the connection.** Every client opens its gate
   connection with `CMD_GET_SVRLIST`, which carries `patch_version` and
   `dlc_version`. The server peeks that frame without consuming it. OBSERVED
   values: PES 2015 1.01.00 / 1.00, PES 2016 1.01.00 / 0.00, PES 2017 1.04.01 /
   3.00, PES 2018 1.05.02 / 4.01, PES 2019 1.06.00 / 6.00, PES 2020 1.08.01 /
   8.00. PES 2021's 1.07.02 / 7.00 is the build the recorded session's manifest
   reported to it (INFERRED for the frame). Nothing else in that request
   differs between titles: the field set, `client`, `lang` and `timeout` are
   the same. PES 2015 and PES 2016 share a patch and are split by the data
   pack version. These are each title's last build; an earlier build can
   coincide with another title's and is not in the table, and a client with an
   unlisted build moves to the next step. The server's replies are chosen by
   this verdict, so the title-specific parts (the url list, the versions, the
   handlers) are those of the identified title from the first reply on.
2. **HTTP requests from the same address.** Before the gate, PES 2015 to PES
   2020 post `GateInfo.php` naming `titleCode` (OBSERVED for 2015 to 2020; PES 2021
   does not post it), and the Steam generation's
   document paths carry the title's prefix (`/pes2018/...`). The server notes
   (address, title, time) and a gate connection with no usable build takes the
   title of the newest note from its address inside `http_window_secs` (120).
3. **The same address's earlier gate connections.** The account connection
   opens with `CMD_GET_CHALLENGECODE`, which carries no build; it takes the
   title step 1 identified for that address, for `session_secs` (1800).
4. **A default.** The title with `gate_default = true` in its `[[titles]]`
   entry, else the first of the group in the file, when the address has no live
   note. The server logs a warning with the reason; a race is logged the same
   way but takes the most recent title.

One address with live evidence for one title is that title. With evidence for
several (two players behind one address on different titles of one group), a
connection that opens within `adjacent_secs` (5) of one title's request and of
no other's is that request's own: the account connection follows its HTTP
authentication by well under a second, so it is identified. A later connection
with no build, minutes after either title spoke, cannot be told from the other
player's, so the title most recently seen from the address is used (CHOSEN) and
the log says "race". A title whose connections have all closed stops counting
after `closed_grace_secs` (120). That is the limit of
this design for two players on one address. Step 1 is not affected, because it
reads the connection's own bytes, so a client whose build is in the table is
identified correctly however many other games share its address. A connection
that sends nothing within `peek_secs` (3) is handled as one with no first
request.

Tunables are the `[gate_detect]` table; every value is CHOSEN.

## Redirecting by hosts file

The game's server names can be pointed at the server in the hosts file
instead of the hook. The hosts file moves names and never ports, so this works
only for what the client reaches on its own default port:

- The gate, on the table's port. The ports of account, menu, lobby and chat are
  told to the client by the gate.
- HTTP on 80, one listener for every title: `GateInfo.php` and the info files
  (PES 2010 to PES 2020), the terms, authentication and live-data routes (the
  url list names `asset_port`), the STUN address request of PES 2019 and PES
  2020, and PES 2008's and PES 2009's web host. Set `http_port = 80` and
  `asset_port = 80` and the server binds port 80 once. Requests are told apart
  by what they carry: the `titleCode` of `GateInfo.php`, the title prefix of an
  asset path (`/pes2018/...`, unprefixed paths are PES 2021's and the 2010 to
  2013 documents), the user agent, and for `pes2008web.` and `pes2009web.`
  the host name, which is the only route that answers every GET. With
  `asset_port` on another port the same routes answer there and on
  `http_port`. A PES 2013 client given a URL on port 80 fetches it plain.
  `GateInfo.php` is answered `200` `text/plain` for PES 2017 to PES 2021 with four lines, `STATUS: 200`, `API_STATUS: 0`, `LOG_ACTIVE: 0` and `SERVER_TIME: <Unix seconds>`. READ from the FL27 client's parser (`KEY: value` lines, `STATUS` must be 200, a zero `API_STATUS` or `LOG_ACTIVE` turns the log upload off); INFERRED for PES 2017 to PES 2020, which share the library. FL27 is taken to post `titleCode` `PES2021` (not read from the client); any other code is still answered `501`. The info path of PES 2021 (`/XME994-E1/info/info_<lang>.txt`) answers `200`, empty unless text is configured.
- STUN on UDP 3478 (`stun_port = 3478`), with each title's STUN name pointed at
  the server.

Names to redirect (`crates/pes-server/src/client_config.rs` holds the full
list, and the account page's game downloads write it):

| Title | Gate | STUN |
|---|---|---|
| PES 2015 | `pes15-pc-gate.winning-eleven.net` | `pes15pcstun.winning-eleven.net` |
| PES 2016 | `pes16-pc-gate.winning-eleven.net` | `pes16pcstun.winning-eleven.net` |
| PES 2017 | `pes17-pc-gate.cs.konami.net` | `pes17-pc-stun.cs.konami.net` |
| PES 2018 | `pes18-pc-gate.cs.konami.net` | `pes18-pc-stun.cs.konami.net` |
| PES 2019 | `pes19-x64-gate.cs.konami.net` | `pes19-x64-stun.cs.konami.net` |
| PES 2020 | `pes20-x64-gate.cs.konami.net` | `pes20-x64-stun.cs.konami.net` |
| PES 2021 | `pes21-x64-gate.cs.konami.net` | `pes21-x64-stun.cs.konami.net` |

PES 2015 and PES 2016 also use `ntl.konamionline.com` and
`info.service.konamionline.com`. A hosts-file-only setup has not been run on a
client; this is what the reads and the observed traffic imply.

Still needs the hook (`tools/dnshook`):

- **TLS.** A hosts file cannot change a URL's scheme. Where a client requests
  `https://` (PES 2010 to PES 2013 set the secure flag for every port but 80, OBSERVED;
  the `ntl` GateInfo table of PES 2017 to PES 2021 lists https forms, READ),
  the name must present a certificate the client trusts, or the hook's
  `tls = "strip"` sends the request as plain HTTP.
- **Non-Steam copies** of PES 2015 to PES 2021: the identity the hook reports
  (`steam_id`, the account's linked Steam id, and `steam_secret`).
- **Fixed ports other than the gate**: PES 2009's web port 443 (`own_ports`), registry values for CD-key
  titles, and PES 2014's online-menu memory write.

PES 2013 asks for TLS on every asset request whose URL port is not 80 (READ,
OBSERVED). A hosts-only PES 2013 player works with `asset_port = 80`: plain
HTTP on 80, gate 15010, account 28011, menu 28012, no certificate. Any other
`asset_port` needs `tls = "strip"` in `tools/dnshook` or a trusted
certificate. The server binds the asset routes for any key-value title and
serves them on port 80 together with the discovery service.

## STUN: UDP, optional, off by default

Every title plays peer to peer and has to learn its own external address
before the server can introduce it to anyone, which is what `pes-stun` answers
(`crates/pes-stun/src/server.rs`, default port 3478, RFC 3489 binding
requests). Set `stun_port` in `revoserver.toml` to turn it on. It also
listens on `stun_port` + 1, the second address RFC 3489's `CHANGE-REQUEST`
tests need: PES6's network test sends one, and with no answer the game says
"Unable to transmit using UDP port 5730" and will not go online (observed).
`stun_alternate` names another second address (`":3480"` or `ip:port`), and
`"none"` turns the second socket off. All of it is UDP. `revoserver` binds
and answers STUN itself - there is no separate STUN binary to run or open a
port for beyond the one(s) configured.

The addresses a response announces (its origin and the alternate) are the
sockets' own unless told otherwise: `stun_public_ip` announces a public
address in place of a LAN one the server is bound to, and `stun_lan_ip` turns
on split horizon, answering a loopback request with `127.0.0.1`, a private or
link-local one with the LAN address and anything else with the public
address (`stun_public_ip`, else `advertise_ip`).

### STUN: CPU cost and capacity (OBSERVED, 2026-10-28)

`crates/pes-stun/src/load.rs` sends binding requests at 60 a second per client to the real listener, on its own single-threaded runtime, and reads that thread's scheduled time and allocations (`cargo test --release -p pes-stun --features listener -- --ignored --nocapture stun_load_report`). One reply per request and no state beyond the per-address limiter, as expected, so it is cheap. The one finding was that building a response took thirteen small allocations (one per attribute and address); it takes one now, with identical bytes.

| Clients | Requests/s | CPU ms/s before | CPU ms/s after | Allocs per request before / after | Round trip p50 / p99 (us) before | Round trip p50 / p99 (us) after |
|---|---|---|---|---|---|---|
| 2 | 120 | 1.7 | 0.7 | 13 / 1 | 45 / 102 | 17 / 73 |
| 4 | 240 | 1.8 | 1.4 | 13 / 1 | 33 / 80 | 23 / 85 |
| 8 | 480 | 3.5 | 1.6 | 13 / 1 | 58 / 115 | 20 / 70 |
| 22 | 1319 | 4.5 | 3.8 | 13 / 1 | 47 / 147 | 41 / 108 |
| 40 | 2399 | 8.3 | 8.7 | 13 / 1 | 84 / 271 | 105 / 433 |

A request costs 3 to 4 us of the server thread, nearly all of it the receive and the send. Ten thousand requests a second is about 4% of a core. Failure modes were already covered: responses per source address per second are capped (100 by default, `pes-stun`'s limiter) and the table of tracked addresses is bounded at 65,536, a datagram that is not a binding request is dropped without a reply, and the receive loop backs off on a failing socket.

## Match traffic: UDP, negotiated at match time, unpredictable

Once paired, two clients connect to each other directly over UDP ports they
negotiate as part of the match handshake (NTL for the key-value titles,
PES5/PES6/WE9's own scheme for the fixed-binary ones). No firewall rule here
can predict those ports in advance, because the server never chooses them -
the *clients* pick ephemeral local ports and report them to each other through
the server. This is exactly the traffic `pes-relay` exists to substitute for
when the two clients cannot reach each other directly (see below).

## The relay: UDP, opt-in, a fixed port range

`crates/pes-relay` is off unless `[relay] enabled = true`. When on, it binds a
range of UDP ports given by `[relay] port_first`/`port_last` (default
30000-30999, chosen to sit clear of both the registered range and the range
Linux hands out on its own), two per relayed pair. That whole range has to be
reachable from wherever a relayed player's client runs, in both directions,
the same as any other UDP hole in a firewall - there is nothing to negotiate
about it since the server, not the client, owns these ports.

Whether a match is relayed is a decision made per room (`World::room_is_relayed`):
any participant with `RelayPolicy::Relayed` on their account relays the whole
match, and - if `[relay] auto_by_nat_type` is on - so does any participant
whose own reported NAT type says its client would refuse a direct peer (see
the development log and "Automatic, on top of the per-account
opt-in"). Neither changes what ports need to be open; both only change how
often the relay range gets used instead of a direct connection.

`[relay] observed_address = true` (off by default) changes what a PES5/PES6
player's peers are told before any relay: the primary address the client
reports in `0x4202` is replaced by the address its connection came from,
keeping the port, whenever that address is routable. A client behind NAT
reports its LAN address, which reaches nobody outside; a server on the
player's own LAN sees a private address and keeps the client's report.

### Relay: CPU cost and capacity (OBSERVED, 2026-10-28)

`crates/pes-relay/src/load.rs` allocates real pairs (each side expecting its own address), has a host and a joiner latch them, and then sends 100-byte datagrams 60 times a second in each direction of every pair, so a 4-player room in the star topology is 3 pairs. The relay runs on its own single-threaded runtime; its scheduled time (kernel work included) and allocations are read over a 4 s window (`cargo test --release -p pes-relay -- --ignored --nocapture relay_load_report`; `RELAY_BATCH=1` turns batching off). The rate is CHOSEN: nobody has captured PES 4 match traffic, so 60 a second is the pessimistic case of the key-value titles.

| Pairs (clients) | Datagrams in/s | CPU ms/s before | CPU ms/s after | Allocs per datagram before / after | Latency p50 / p99 (us) before | Latency p50 / p99 (us) after | Lost |
|---|---|---|---|---|---|---|---|
| 1 (2) | 120 | 2.2 | 1.1 | 1.08 / 0.08 | 69 / 133 | 22 / 96 | 0 |
| 3 (4) | 360 | 3.9 | 3.5 | 1.03 / 0.03 | 65 / 122 | 67 / 220 | 0 |
| 7 (8) | 840 | 6.2 | 4.2 | 1.01 / 0.01 | 76 / 169 | 48 / 111 | 0 |
| 21 (22) | 2519 | 18.0 | 14.3 | 1.00 / 0.00 | 183 / 784 | 138 / 498 | 0 |
| 30 (10 rooms of 4) | 3599 | 27.6 | 20.5 | 1.00 / 0.00 | 264 / 592 | 197 / 563 | 0 |

A pair costs about 0.7 ms of one core per second at this rate; ten four-player rooms cost 2%, a 22-player star 1.4%. Almost all of it is system time (at 30 pairs, 15 of 20.5 ms/s): the datapath was already batched (`recvmmsg`/`sendmmsg`) and does not parse the payload, so there is little left in user space to remove. The changes, each leaving the bytes forwarded identical: the batch's send results were a fresh vector per call and are now kept between calls (the one allocation per datagram above); the kernel argument arrays for a batch were 12 KiB zeroed on every call whatever the batch held and now only the entries in use are written; the per-datagram state took six lock acquisitions and three clock readings and now takes three locks and one reading per received batch (the activity time is an atomic, the assignment a set-once cell, and a side's latch and last-heard time share one lock).

Failure modes, already in place and tested: an allocation is released after `idle_timeout` with no forwarded traffic and after `max_lifetime` however busy (`DEFAULT_IDLE_TIMEOUT` 5 min, `DEFAULT_MAX_LIFETIME` 3 h), a pair waiting in the pool latches nothing, a side accepts only its latched or expected source, each direction of a pair is rate limited (300 datagrams and 256 KiB a second, with a one-second burst), and the number of pairs is capped. Added: the pairing service answers "busy" to a source address past 100 requests a second without parsing them (it was unlimited, and every request walked every held code), and it sweeps its held codes at most every 100 ms, noticing a reclaimed pair for the code in the request at once.

## The web panel: TCP, optional

`[web] port` (0 means off) binds the account and admin panel, plain HTTP, on
`[web] bind` or the deployment's own `bind` if that is empty. Put a TLS front
in front of it (`tools/tls-front/`) rather than opening it to players
unencrypted; nothing about this port needs to be reachable by a game client.

## Checking reachability from outside the network

The one thing worth checking before telling a player their game "should just
work": whether the gate port they will connect to actually answers, from
somewhere that is not the server's host or its LAN. Three ways, in order of how
much they tell you:

1. **A bare TCP connect**, from another network (a phone on cellular data, a
   cloud VM, a friend): `nc -zv <advertise_ip> <gate port>`. This only proves
   the port is open, not that anything meaningful is listening on it.

2. **`probe-gate`** (`crates/pes-proxy/src/bin/probe-gate.rs`) speaks the real
   client-side protocol and asks a server which framing it uses, which is a
   real answer instead of a bare connect:

   ```
   cargo run -p revoserver-proxy --bin probe-gate -- <advertise_ip> --port 15010 --port 20000 --port 10000
   ```

   Point it at your own `advertise_ip` from outside your network (a cloud VM
   works well for this) and each port that should be a key-value gate should
   report which framing it decoded. A port that connects but reports nothing
   readable is a framing or `advertise_ip` mismatch, not a firewall problem -
   see `docs/setup.md`'s troubleshooting notes on `advertise_ip`.

3. **A real client**, from a residential connection behind its own NAT, all
   the way to a started match. This is the only check that also exercises
   STUN and, if configured, the relay's port range, neither of which a TCP
   probe touches at all.

There is no `revoserver probe` subcommand; `probe-gate` is the tool this
project already has for step 2, built for exactly this question against PES
2021's framing and useful against any title in the family.

## Client check for a shared gate

OBSERVED 2026-10-30 (PES 2019 with PES 2020 on 10000, PES 2015 with PES 2016 on 15800, each pair started in both orders; all gate connections identified by `Build` for the first request, `Session` or `Http` for the account connection, no `race` line, no `ERROR`, both clients at their menus at once). The procedure it was run with needs two retail clients of the same group on one server, each
with an existing install (a new install counts as a new machine for the
activation limit of the Steam titles):

1. Configure PES 2019 and PES 2020 (or any two of PES 2017 to PES 2021) with
   `gate = 10000`, `gate_default` on one, and no `own_ports` gate. Start the
   server with `RUST_LOG=info`. Confirm one `listening` line for port 10000 and
   one "one gate listener for several titles" line.
2. Start PES 2019 and go online as far as the main menu. The log must show
   "shared gate: title identified" with `title=pes2019` and `Build` for the gate
   connection, then `pes2019` with `Http` or `Session` for the account connection. The
   client reaches its online menu.
3. Start PES 2020 the same way, from the same address, while PES 2019 is still
   running. The gate connection shows `pes2020` / `Build`. The client reaches
   its online menu. Each account connection follows its own HTTP
   authentication within a second, so it should log `Http` for its own title.
   A later connection without a build may log "race" and use the most recent title: that
   is the same-address fallback, not a failure of the check; note which
   connection it was and whether that client went on working.
4. Reverse the order, then repeat with PES 2015 and PES 2016 on 15800.
5. Pass: both clients at their menus at once, no `ERROR` in the log, and every
   gate connection identified as `Build`.
