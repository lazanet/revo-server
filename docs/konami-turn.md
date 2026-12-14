# PES 2021 TURN: what the client does and what the server provides

Read from the PES 2021 image (`pes21-dump.bin`, base `0x140000000`, Ghidra
12.1.3), and observed on two retail clients under a debugger and in packet
captures. Labels follow the project's rules: READ is client code, OBSERVED is
what a running client did, INFERRED is a reading nothing has checked, CHOSEN
is this project's value. Context is in
`docs/konami-game-relay.md`: a co-op member's peer record never carries an
address, so the plain peer-to-peer strategy has nothing to connect to, and
the TURN branch of the same strategy family is the one path that needs none.

## What the client does (READ)

1. In config mode 1 (`game_sycom` `P2P`) the session creates `ConnectTurnTask`
   (Action `0x1411e76e0`, singleton `0x14370cbf8`) from `0x141148f30`.
2. State 2 (`0x1411e77b0`) fetches `CMD_GET_TURN_SERVER_LIST` over HTTP
   (`/ntl/turn/serverlist`; request `pid`, optionally `turn_account_param`,
   and `turn_time_limit`). It needs `NOERR`; it retries up to four times, ten
   seconds apart. A list with no servers ends the task with no TURN.
3. A non-empty list changes the strategy chosen by `0x1411af8a0`: `turn_mode`
   (a client variable, default 0) 0 or 2 gives `...WithTurn`, 1 `...TurnOnly`,
   3 plain. Nothing in the server environment sets `turn_mode`, so the default
   is WithTurn. An empty list gives plain `P2pFullMesh`.
4. The strategy's TURN object allocates on a server of the list (`ntl::TurnClient`,
   methods named `GetNonce`, `Allocate`, `Free`, `RefreshPermission`, `Refresh`).
   The error handler (`0x142070640`) names the RFC 5766 codes 401, 437, 438
   and 441 and builds the integrity key from `username:realm:password`, so the
   credentials are long-term (RFC 5389 section 10.2) and the realm and nonce
   come from the server's 401.
5. Once allocated (object state 2), the strategy's update hooks (`0x1412340b0`
   and `0x141235e30`) copy the allocation's relayed address, an opaque blob of
   at most 20 bytes, into the TURN parameter object (`+0xa0`, size `+0xb0`);
   `ConnectTurnTask` state 3 (`0x1411e7a60`) sends it as
   `CMD_SEND_TURN_ADDRESS_DATA` (`pid`, `address` base64, `address_data_size`)
   and waits for `NOERR`.
6. The peer's blob arrives as the push `CMD_WATCH_TURN_ADDRESS_DATA`
   (`address` base64 text, `address_data_size` number; handler `0x1412182b0`).
   The push has **no sender field**; the handler stores one blob in the TURN
   parameter object (`+0xb8`), and the strategies' other hooks (`0x141233fa0`
   for TurnOnly, `0x141235d20` for WithTurn) copy it into the TURN object
   as the peer's relayed address. So the design is a pair; for more players
   it cannot say whose address is whose.
7. Both strategies do this whatever the member records hold, so a peer with no
   address is reached through its relayed address.

## How the client reaches the TURN server (OBSERVED)

- The list store (`0x14123ec10`) keeps an entry only when `port` and
  `tls_port` are both non-zero (READ). Given such an entry the client chooses
  WithTurn and connects over **TCP to `tls_port`**. It never sent UDP to
  `port`.
- It opens with a TLS 1.2 ClientHello. The offered suites include
  ECDHE-RSA-AES256-GCM-SHA384, the ECDHE-ECDSA and ECDHE-RSA AES-GCM suites,
  and CHACHA20-POLY1305.
- With `server_certificate` empty in the list it accepts an arbitrary
  self-signed certificate: a test server presenting an openssl self-signed RSA
  certificate (CN and SAN the server's LAN address) completed the handshake,
  negotiating TLSv1.2 ECDHE-RSA-AES256-GCM-SHA384. It has not been seen with
  an ECDSA certificate.
- Its first application data is one 64-byte Allocate:

  ```
  0003002c 2112a442 b5d8faee795816477fda3494   Allocate, length 44, transaction id
  000d0004 0000003c                            LIFETIME 60
  00190004 11000000                            REQUESTED-TRANSPORT 17 (UDP)
  80300000                                     0x8030, length 0
  80220009 6b74632d302e302e30000000            SOFTWARE "ktc-0.0.0"
  80280004 27986f3d                            FINGERPRINT
  ```

  No USERNAME: it expects the 401 with realm and nonce and retries with
  long-term credentials. The FINGERPRINT checks out against RFC 5389's CRC
  (`crates/pes-turn/src/stun.rs` tests it on these bytes).

## The second allocation, over DTLS (OBSERVED)

The TLS allocation is not the one the client keeps. Two retail clients, under
a debugger and in the server's log, did this:

1. TLS to the listed server's `tls_port`, 401, the authenticated Allocate,
   and the server's success.
2. The success carries SOFTWARE, which the client parses as
   `<host>:<port>,<text>,<state>` (READ, see `Shared::allocate_reply`). This
   server sends `"<host>:<port>,pes-turn,0"`, naming itself and the port the
   request came in on, so over TLS that is the TLS port.
3. The client allocates **again on the named host and port, over UDP with
   DTLS**. Its first datagram to UDP 3480 (the TLS port of that deployment,
   and also its UDP port) is a DTLS ClientHello:

   ```
   16 feff 0000 000000000000 00b0       handshake record, DTLS 1.0, epoch 0, length 176
   01 0000a4 0000 000000 0000a4         ClientHello, length 164, message_seq 0, unfragmented
   fefd                                 client_version DTLS 1.2
   259ac1400a046d1c98e7e33cccfac380d85edc73129e59cd4617a3382e1a41f8   random
   00                                   no session id
   00                                   no cookie
   0038 c02c c030 009f cca9 cca8 ccaa c02b c02f 009e c024 c028 006b
        c023 c027 0067 c00a c014 0039 c009 c013 0033 009d 009c 003d 003c ...
   ```

   It retransmits the same ClientHello about once a second while nothing
   answers. The suite list and its order are OpenSSL 1.1's default
   (INFERRED); 66 bytes remain for extensions, which fits OpenSSL 1.1.0's
   ec_point_formats, supported_groups, session_ticket, extended_master_secret
   and signature_algorithms exactly (INFERRED: the observed bytes stop
   before the extensions).

4. Inside DTLS it runs the same TURN exchange as over TLS (OBSERVED): 401,
   authenticated Allocate, Refresh, and ChannelBind for the peer's relayed
   address. It frees its TLS allocation with a Refresh once the DTLS one
   stands.

The extensions turned out exactly as inferred (OBSERVED, decoded from a
capture): ec_point_formats, supported_groups (x25519, secp256r1, secp521r1,
secp384r1), session_ticket, extended_master_secret, signature_algorithms; no
compression. The client carries OpenSSL 1.1.0i (its version string). It
accepts the generated ECDSA certificate and negotiates
ECDHE-ECDSA-AES256-GCM-SHA384 with the extended master secret.

### Its application records are not standard (OBSERVED)

Decrypted offline with the session's key log (an OpenSSL `s_server` stood in
for this server, and tshark used its key log):

- Every application record's length counts **two bytes after the GCM tag**
  that are not AEAD output. They are copied from inside the tag, at an offset
  that moves with the record sequence number, so they are buffer junk, not a
  checksum. With them a standard decrypt fails; OpenSSL's own DTLS server
  drops these records just as this server's library did. Without them the
  record authenticates.
- Every message ends in a **NUL**: the first DTLS Allocate is the 64-byte
  TURN message plus `00`.
- The client's own handshake records (its Finished) are standard.
- Once allocated, it sends records of **the same session from another of its
  UDP ports** (same epoch, continuing sequence numbers): its Refreshes came
  from a second port.

What this server does about it (`crates/pes-turn/src/server.rs`): an
application record that yields nothing is retried without its last two
bytes; once a session has shown the layout, its replies end in a NUL as well
(standard records, without the client's trailer: with the trailer the
client read nothing, without the NUL it read nothing either, INFERRED from
its retransmissions); and an application record from an unknown port is
offered to the sessions of the same host, the one it authenticates in taking
that port for receiving and replying.

### Where co-op stops (OBSERVED)

With all of the above both clients allocate over TLS and DTLS, exchange
their relayed addresses through `CMD_SEND_TURN_ADDRESS_DATA` /
`CMD_WATCH_TURN_ADDRESS_DATA` (each blob is `00`, port big-endian, IPv4
little-endian), and bind channels to each other's relayed address. The
WithTurn strategy's connection object reaches state 2 and its connect call
succeeds; the mesh step (`0x1411fd3f0`) then sits in state 4 and 5 and the
session fails with `ER_CONNECT`, `failed_reason` 1 (no longer 2), and
`CMD_SEND_MATCHING_RESULT` carries `MXNV_0013`. Neither client sends any
peer data: no ChannelData, no Send indication, nothing to a relay port and
nothing between the clients directly.

So `tls_port` and `port` must be the same number: the DTLS step goes to UDP
at the TLS port. The server warns at start-up when they differ.

## What the server provides

`[turn]` in the configuration, off by default:

```toml
[turn]
enabled = true
host = "192.168.0.10"   # reachable from the client's LAN interface; empty = advertise_ip
port = 3478             # UDP
tls_port = 3478         # TCP, TLS; 0 or absent = the same number as port
tls_cert = ""           # PEM chain; empty with tls_key empty = self-signed at start-up
tls_key = ""            # PEM private key
relay_port_first = 32000
relay_port_last = 32199
```

- `crates/pes-turn`: TURN over UDP on `port`, over TLS on TCP `tls_port`,
  and over DTLS 1.2 on the same UDP socket as plain UDP; one allocation
  table and one message handler for all three. Binding; Allocate
  (401 challenge with realm and nonce, then integrity); Refresh;
  CreatePermission; ChannelBind; Send and Data indications; ChannelData. A
  response carries a FINGERPRINT when its request did. On TLS the stream is
  framed per RFC 5766 section 11.5 (STUN by its header length, ChannelData
  padded to four bytes both ways), an allocation belongs to its connection and
  is freed when the connection closes, and relayed data from a permitted peer
  goes back over that connection. The relayed side is UDP from the configured
  range in every case.
- DTLS shares the UDP socket. The first byte of each datagram separates the
  protocols per RFC 7983: 20-63 is DTLS, everything else goes to the plain
  handler as before (0-3 STUN, 64-79 ChannelData). A handshake record from
  an address with no session starts one (DTLS 1.2, server role); a session's
  application data is handled as one TURN message per record, and replies,
  Data indications and ChannelData (unpadded, as on UDP) go back as
  application data on the same session. An allocation made over DTLS belongs
  to its session and is freed when the client sends close_notify, when the
  session fails, when the same address starts a new handshake after the old
  one connected, or after the session has heard nothing for the longest
  lifetime granted plus 60 seconds (CHOSEN; a client holding an allocation
  refreshes it within its lifetime, so only one that has gone away is that
  quiet). The library's cookie exchange (HelloVerifyRequest) is left on,
  which costs the client one round trip and is what DTLS clients expect; no
  client certificate is asked for. Sessions are capped at twice
  `max_allocations`, as TLS connections are. A test runs a DTLS client
  against a TLS client through their relayed addresses in both directions,
  and another runs plain STUN beside a DTLS handshake and allocation.
- The DTLS library is `dimpl` (DTLS 1.2, sans-IO, with its pure-Rust crypto
  backend; no OpenSSL, no aws-lc). It offers ECDHE-ECDSA with AES-256-GCM
  (`c02c`, the client's first choice), AES-128-GCM (`c02b`) and
  CHACHA20-POLY1305 (`cca9`), all in the client's list, and it requires the
  extended master secret extension, which OpenSSL 1.1 sends by default.
  **It cannot sign with RSA.** `webrtc-dtls` was the other candidate: its
  signing code has an RSA path, but its configuration check refuses an RSA
  key before a handshake starts, so it is no better on RSA, and it would
  need a fake connection object and several tasks per peer to share the
  socket.
- The DTLS certificate (CHOSEN): the TLS one when its key is ECDSA P-256 or
  P-384 (the generated one is), otherwise a self-signed ECDSA P-256
  certificate generated at start-up for `host`, with a warning in the log.
  If the configured certificate is RSA, over DTLS the
  client meets an ECDSA certificate it was never seen take. It offers the
  ECDHE-ECDSA suites, and it did not check the TLS certificate at all, so it
  is expected to take it (INFERRED). Every relayed address is `host:<port>`; traffic between
  two allocations is handed over inside the process, so it works
  behind a container's address translation. Tests run the whole exchange
  between two UDP clients and between two TLS clients (the TLS one starting
  from the client's own Allocate bytes above), check stream framing, and
  check the hash and address encodings against RFC 2202 and RFC 5769.
- The certificate (CHOSEN): `tls_cert` and `tls_key` when set, otherwise a
  self-signed one generated at every start for `host`. The generated key is
  ECDSA P-256 because `ring`, the only crypto backend this project builds
  for the ARMv6 target, cannot generate RSA keys. If the client refuses it,
  give it the RSA certificate it was seen accepting:

  ```
  openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj /CN=192.168.0.10 \
      -addext subjectAltName=IP:192.168.0.10 -keyout turn-key.pem -out turn-cert.pem
  ```
- `/ntl/turn/serverlist` answers one server, `zone` 0, `address` host,
  `port`, `tls_port` the TLS listener's port, `id` and `pw` minted for the
  asking `pid`, `origin` empty, `server_certificate` empty (CHOSEN; an empty
  one is what makes the client accept any certificate). Logins are
  `<expiry>:<pid>` with a password derived from the server secret, valid for
  `credential_ttl_secs`.
- `CMD_SEND_TURN_ADDRESS_DATA` is acknowledged and handed, as
  `CMD_WATCH_TURN_ADDRESS_DATA`, to every other member of the sender's match
  room (a quick match room, or the room a paired co-op match gets).

## Not settled by the code

Each is a check, with where to look.

- The DTLS handshake completes and the client runs the same TURN exchange
  inside it (OBSERVED, "The second allocation, over DTLS"); the first two
  open questions of earlier revisions are resolved there. The server still
  logs `turn dtls handshake failed` with the library's reason when one fails.
- **Which allocation the client advertises** with
  `CMD_SEND_TURN_ADDRESS_DATA`: the TLS one, the DTLS one, or whichever came
  last. The relayed port in the blob says which.

- **Attributes the client requires in replies.** Its first Allocate is above
  (OBSERVED); what `0x8030` means is not known, and the server ignores it.
  Success replies carry XOR-RELAYED-ADDRESS, LIFETIME, XOR-MAPPED-ADDRESS,
  MESSAGE-INTEGRITY and, since the client sends one, FINGERPRINT. On TLS,
  XOR-MAPPED-ADDRESS is the TCP connection's remote address. If the client
  rejects a reply, break at the integrity check `0x14207b0d0` (called from
  `0x142070640`) and compare its inputs with the reply bytes.
- **Whether the client takes the generated ECDSA certificate.** It offered
  ECDHE-ECDSA suites but was only seen accepting RSA. A handshake failure in
  the server's log (`turn tls handshake failed`) is the sign; the fix is
  `tls_cert`/`tls_key` with an RSA certificate.
- **Whether `WithTurn` falls back or tries TURN at once** for a peer whose
  direct addresses are zero. The hooks above feed the peer blob in regardless;
  the strategy's connect ordering (`0x141234e60`) was not traced.
- **`zone`, `origin`, `server_certificate`, `turn_account_param`,
  `turn_time_limit`.** `zone` is the first field of each list entry
  (registered per server by `0x1411f61d0`); `turn_time_limit` defaults to 60 in
  the parameter object (`+0x80`), matching the Allocate's LIFETIME 60. What a
  non-empty `server_certificate` does (pinning, presumably) is not read.
- **The blob's format** is the client's own (`0x1411e7a60` copies at most 20
  bytes); the server relays it untouched.
- **The `CMD_WATCH_TURN_ADDRESS_DATA` watch request** (armed from `0x141152bd0`)
  is not given a reply of its own here; other standing watches work the same
  way, but this one has not been run.
- **Co-op room scope.** Both players of a paired co-op match share its room, so
  a pair (vs COM co-op with two humans) gets each other's address. Three or
  four humans would receive several blobs and the client keeps one.

## Permissions last as long as the allocation (OBSERVED 2026-10-25, PES 2020)

Two PES 2020 clients carried a Friendly Match Lobby room match through this server's TURN. The first run ended on both clients with
`DISCONN_P2P` (`GNCX_0003`) 315 s after the allocations, just past the 300 s RFC 5766 gives a permission, and no
`CreatePermission` or `ChannelBind` arrived from the clients in that time. A permission is now kept until its allocation lapses
(CHOSEN, `permission_until` in `crates/pes-turn/src/server.rs`) and a `Refresh` extends both. A run after the change played a match
of 515 s to Full Time.

## CPU cost and capacity (OBSERVED, 2026-10-28)

Measured with `crates/pes-turn/src/load.rs`: synthetic clients speaking the real protocol (the PES 2021 client's own first Allocate, the 401 challenge, a signed Allocate, CreatePermission and ChannelBind for every other member of the room, then ChannelData) against the real `TurnServer`, over plain UDP, TLS and DTLS. The server runs on its own single-threaded runtime on a named thread; its scheduled time (`/proc/thread-self/schedstat`, kernel work for its sockets included) and its allocations are read before and after a 4 s window, so the figures are the server's alone and not the clients'. A 16-core desktop CPU, loopback.

Rates. CHOSEN, because no PES 2020 or 2021 TURN run recorded a packet rate: every client sends 100-byte ChannelData 60 times a second to each other member of its room (a 60 Hz step in a full mesh), with a random phase per client. A room of N therefore carries N x (N-1) x 60 datagrams a second in, and the same out. Reports: `cargo test --release -p pes-turn -- --ignored --nocapture turn_load_report` (`TURN_LOAD_KINDS=udp,tls,dtls`, `TURN_LOAD_SCEN=10x4`, `TURN_LOAD_SECS=4` narrow it).

CPU is milliseconds of one core per second of play. The server is one task per allocation plus the sockets on a single thread here; the production runtime spreads them over its workers, so these are the cost in total and the worst case for latency.

| Transport | Rooms x players | In/s | CPU ms/s before | CPU ms/s after | Allocs per packet before / after | Latency p50 / p99 (us) before | Latency p50 / p99 (us) after | Lost after |
|---|---|---|---|---|---|---|---|---|
| udp | 1x2 | 120 | 2.7 | 2.7 | 1.1 / 0.1 | 40 / 106 | 43 / 153 | 0.00% |
| udp | 1x4 | 720 | 13.9 | 6.6 | 1.0 / 0.0 | 121 / 170 | 52 / 1385 | 0.00% |
| udp | 1x8 | 3355 | 24.5 | 15.4 | 1.0 / 0.0 | 108 / 209 | 71 / 360 | 0.00% |
| udp | 1x22 | 27709 | 170.3 | 96.2 | 1.0 / 0.0 | 376 / 1040 | 181 / 994 | 0.05% |
| udp | 10x4 | 7193 | 81.9 | 37.2 | 1.0 / 0.0 | 187 / 403 | 65 / 208 | 0.00% |
| tls | 1x2 | 120 | 5.4 | 3.7 | 4.1 / 3.1 | 91 / 167 | 98 / 229 | 0.00% |
| tls | 1x4 | 719 | 12.1 | 9.8 | 4.0 / 3.0 | 116 / 195 | 83 / 262 | 0.00% |
| tls | 1x8 | 3359 | 43.5 | 26.9 | 4.0 / 2.7 | 167 / 321 | 149 / 459 | 0.00% |
| tls | 1x22 | 27688 | 263.0 | 135.7 | 4.0 / 2.5 | 675 / 1551 | 307 / 1582 | 0.00% |
| tls | 10x4 | 7196 | 115.7 | 72.0 | 4.0 / 2.9 | 246 / 576 | 143 / 816 | 0.00% |
| dtls | 1x2 | 120 | 5.3 | 3.2 | 8.1 / 6.1 | 77 / 201 | 85 / 904 | 0.00% |
| dtls | 1x4 | 720 | 14.4 | 11.8 | 8.0 / 6.0 | 93 / 185 | 97 / 335 | 0.00% |
| dtls | 1x8 | 3358 | 40.5 | 33.1 | 8.0 / 6.0 | 184 / 334 | 113 / 1346 | 0.00% |
| dtls | 1x22 | 27693 | 286.6 | 180.2 | 8.0 / 6.0 | 639 / 1643 | 392 / 1264 | 0.00% |
| dtls | 10x4 | 7195 | 110.1 | 70.0 | 8.0 / 6.0 | 211 / 491 | 130 / 399 | 0.00% |

Allocations are per datagram a client sends (each is one in and one out on the server). The 1x2 and 1x4 rows are mostly timer wakeups and noise (the latency tail there is the load generator's own scheduling, which the "before" column shares). An 8-player room over DTLS costs 3% of one core, a 22-player room 18%, ten four-player rooms 7%; over UDP 1.5%, 10% and 4%.

Where the time goes, from the user/system split of the server thread's time (`of which user / system` in the report): the bottleneck is system calls, not the code. At 22 players over UDP before the change 137 of 170 ms/s were system time. Over TLS and DTLS the record layer adds user time (57 of 136 and 97 of 180 ms/s at 22 players, after) and is the larger share only for DTLS at that size.

What was changed, in order of effect:

- A datagram for another allocation of this server is handed over inside the process. Before, it left the sender's relay socket for the receiver's relay socket, was read by the receiver's task, and was built into a frame there: two system calls, a readiness wakeup and a task switch per datagram to reach a table in the same process. Now the sender's own lock takes the destination's permission, channel and queue, and the frame is built once. This cut the CPU of every transport by 36 to 55% at 22 players and in ten rooms of four. Measured on its own, the three items below it moved ten rooms of four over UDP from 82 to 65 ms/s and left TLS and DTLS where they were (116 to 120 and 110 to 115 ms/s, within the noise of the host); the in-process delivery took the three to 37, 72 and 70. A mesh of allocations makes no relay-socket read at all (asserted by `per_packet_cost_stays_within_budget`). What the destination client receives is byte for byte the same (`legitimate_data_plane_bytes_are_unchanged_on_every_transport`).
- One lock for a client's datagram, not two (the channel lookup and the permission check were separate), and the relay path builds into a reused buffer: allocations per datagram on UDP went from 1.0 to 0.0.
- TLS: the framer hands out a slice of its buffer instead of copying every message and moving the tail down each time; the writer gathers whatever is queued into one TLS record and one send.
- DTLS: application data leaves the engine into one reused buffer instead of a vector per record, and the session's two timers are armed once and moved only when their deadline changes, not rebuilt on every datagram.

What is left is two system calls per datagram (the read from the client's socket and the write to the other client's). INFERRED, not tried: a readiness-driven receive that skips the extra read returning "would block" saves one call in about four at low rates, and `recvmmsg` on the main socket helps only where datagrams queue, which at these rates they mostly do not (wakeups per packet are 0.01 to 0.1 from 8 clients up).

## Limits and failure modes

Allocations expire with their lifetime (a Refresh renews it; the sweep runs every 10 s and also drops the permissions that have lapsed), a TLS connection or DTLS session frees its allocation when it closes, and a DTLS session that has heard nothing for the longest lifetime granted plus 60 s ends. These existed; the first two are covered by tests. Added, all CHOSEN and each with a test in `crates/pes-turn/src/server.rs`:

| Limit | Value | Why |
|---|---|---|
| Allocations, TLS connections and DTLS sessions per source address | 128 each | A whole room can sit behind one carrier-grade NAT address (each player holds a TLS connection, a DTLS session and up to two allocations), and one address must not take the table. Past it an Allocate is refused with 508 and a connection or handshake is dropped. |
| Requests per source address per second | 2000 | Setting up a room of 22 on one address is about a thousand CreatePermission and ChannelBind requests; steady play sends none. Past it a request is dropped before it is parsed or its integrity is checked, so a flood of unauthenticated Allocates costs a header read each and cannot make the server compute a nonce MAC or an HMAC per datagram. |
| Peer addresses permitted per allocation | 256 | A request can carry thousands of XOR-PEER-ADDRESS attributes, and permissions are kept as long as the allocation. Past it CreatePermission answers 508. |
| Channels per allocation | 256 | Same reasoning. 508 from ChannelBind. |
| Datagrams an allocation may send per second | 6000 | A room of 22 at 60 Hz sends 1260; the cap holds an authenticated client to a few megabytes a second. Over it datagrams are dropped, as UDP would. |
| Source addresses tracked | 8192 | Past it a new address is refused until a window lapses, as `pes-stun`'s limiter does. |

Tested and found already safe (OBSERVED): a forged application record, from a session's own address and from a port it never used, does not end the DTLS session; the engine drops it. A datagram for a peer the sender has no permission for, or that the destination holds no permission for, is dropped without a reply (`a_local_peer_without_a_permission_for_the_sender_gets_nothing`).

Remaining: a flood of DTLS ClientHello records from many spoofed addresses can fill the session table (twice `max_allocations`) until the 10 s handshake timeout frees the entries, because the library's cookie exchange runs inside the session. A deployment that sees this should rate-limit UDP to the TURN port at the firewall.
