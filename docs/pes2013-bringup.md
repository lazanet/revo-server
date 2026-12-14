# Bringing up PES 2013 against this server

Observed on 2026-09-15, from a retail PES 2013 (PC, v1.04). Everything here is from the running client, not inferred.

## What works

- **The hook loads and redirects.** PES 2013 imports `DINPUT8.dll` and
  `DirectInput8Create`, which `tools/dnshook` already exports, so the same proxy
  DLL works with no changes. All four hostnames are caught:

      ntl.konamionline.com            -> the HTTP gate
      pes13-pc-gate.winning-eleven.net -> the binary gate
      pes13pcstun-e.winning-eleven.net -> STUN
      info.service.konamionline.com   -> the information service

  Worth noting because this title does **not** import winsock at all: `WS2_32.dll`
  and `getaddrinfo` appear only as strings, so it resolves through a pointer it
  looks up at run time. The hook reaches it through its `GetProcAddress` patch.

- **The HTTP gate answers.** The client sends, over **plain HTTP on port 80**
  with no TLS involved:

      POST /ntl/api/GateInfo.php
      req=<hex>  ->  {"titleCode":"PES2013","locale":"US","version":"1.04","extra":""}

  The corpus capture shows a `301` to HTTPS there, but that came from the
  operator's own web server, not from anything the game requires. Answering the
  POST directly on port 80 is accepted.

- **The reply shape is already right.** PES 2013's binary carries the same five
  keys beside the same request template as PES 2017: `STATUS`, `API_STATUS`,
  `LOG_ACTIVE`, `SERVER_TIME`, `PUT_LOG_URL`. Its NTL strings are the same
  library too. So this generation and the 2017/2021 one share the discovery API.

- **The binary gate is up.** `pes-server` serves `gate-pes2013` on 15010
  alongside PES 2021 on 10000, from one process, each on its own listener.

- **The information service is requested.** `GET /ME287-E1/info/info_en.txt`,
  exactly the path the corpus README recorded. It is now answered 200 rather
  than 404.

## Where it stops

Historical: superseded by docs/pes2013-protocol-shapes.md and docs/titles.md.

    The Pro Evolution Soccer 2013 server is not available at this time.
    Please try again later.

The client resolves `pes13-pc-gate.winning-eleven.net`, fetches the info file,
and then **never opens a TCP connection to 15010** - the recording proxy on that
port logs no client at all.

That is notable against the corpus capture, where the client connected to 15010
*even though* its GateInfo request was never usefully answered: the operator's
server returned a redirect, the TLS connection carried no application data, and
the client still sent its 120-byte `CMD_GET_SVRLIST` 1.2 seconds later. So
reaching the binary gate is not conditional on a good GateInfo reply in that
build, and something else is stopping it here.

The obvious next candidate is the information file's contents: it is currently
served empty, which distinguishes "needs the file" from "needs something in it",
and the client's behaviour did not change when it went from 404 to an empty 200.
Failing that, the technique that worked on PES 2017 applies unchanged - attach
with a gdb session, break where that message is built, and read the
stack.

## What the connection log settles

`tools/dnshook` now logs every outbound `connect`, never redirecting one. It was
added because "the client resolved the gate and then did nothing" is a claim
about an absence, and an absence is exactly what this project has twice mistaken
for a decision the game made.

Across a full boot the client opens **one** connection:

    connecting to 127.0.0.1:80

and that is the information service. It never dials 15010, and on a run with
saved data it does not even post `GateInfo.php` - only the first run, during
first-time setup, did that.

## The information file is displayed, not parsed

Serving `info_en.txt` as `0
` puts a **`0` on the game's loading screen**. So
this endpoint is in-game announcement text rather than a gate on anything, and
the client is content with whatever it gets: 404, an empty 200 and a two-byte
200 all produce the same behaviour afterwards. It is not the blocker.

Where the client actually stops is on that loading screen, showing the
announcement, having dialled nothing else. Whatever it is waiting for is not a
connection it has attempted.

## Running it

The game is not a Steam title, so it gets a prefix of its own and three registry
values under `HKLM\SOFTWARE\WOW6432Node\KONAMI\PES2013` (`code`, `installdir`,
`version`) that the install documents and will not start without.

## The screen was the notice, and the notice was the failure path

Both of the sections above are wrong about what they observed, and the way they
are wrong is worth keeping.

"Where the client actually stops is on that loading screen" was not a loading
screen. It is the notice screen, the one the game shows when it has given up on
going online, and the text on it is `info_en.txt` rendered verbatim - confirmed
by serving three distinctive lines and reading them back off the screen. The
only control it offers is Back. So the information file is neither a gate nor a
red herring: it is the message a player gets *instead of* the online mode, and
seeing it means the attempt already failed.

"The client opens one connection, and never dials 15010" was also true and also
misleading. Online play is not reached from the title screen at all. It is under
MATCH -> RANKED MATCH, and under ONLINE COMMUNITY -> My Communities; entering
either starts the whole sequence. Nothing before that touches the gate, so a
session spent watching the title screen was watching a client that had not been
asked to go online.

## Why the gate was never dialled

The client resolves `pes13-pc-gate.winning-eleven.net` twice, by two different
routes, and only one of them went through `tools/dnshook`.

`pes2013.exe` imports no `ws2_32` at all. Its networking imports are WinINet,
WinHTTP and IpHlpApi, and the `ws2_32` layer resolves names through the host's
`gethostbyname_r`, which appears in no import table this process can see. So one
lookup escaped the hook every time, went to the real resolver, and took twenty
seconds to fail. The client then fetched the notice file and displayed it.

The hook's log said `pes13-pc-gate.winning-eleven.net -> 127.0.0.1` throughout,
because a different call site was being redirected. That log line is the reason
this took as long as it did: it was read as proof the name was handled.

`tools/dnsshim` closes the gap from the Linux side, under every Windows
resolver path at once. With it in place the client dials 15010 on the first try.

## The gate sequence, as a retail client runs it

Observed, end to end, against this server. Each line is one frame in each
direction on the gate connection:

    CMD_GET_SVRLIST      rqid=1  svrtype="GATE" lang="EN" client="NETCLIENT" timeout=20
    CMD_GET_SVRVERSION   rqid=2
    CMD_GET_SVRTIME      rqid=3
    CMD_GET_URLLIST      rqid=4  region="REGION_ALL"
    (reconnect)
    CMD_GET_TOPINFOLIST  rqid=1  region="REGION_NA"

Three things this settled, each of which had stopped the client dead:

- **The server list must contain a `GATE` entry.** The request names
  `svrtype="GATE"`; a list of every other context is not an answer to it, and
  the client reconnects and asks again indefinitely.
- **The inner body's flag byte must be zero.** It selects stored against
  deflate. Set to one over plain text, the reply is discarded before it is
  parsed and the client waits on an open socket forever, showing "Establishing
  communications".
- **The URL list must not be empty.** `url_num=0` gets `ERR_CLIENT_SVRFORMAT`,
  which the client shows as "an unexpected problem has occurred while
  communicating with the PES2013 server".

`CMD_GET_TOPINFOLIST` is this generation's spelling of what PES 2021 calls
`CMD_GET_GLOBALINFOTITLELIST`, and the reply is the same shape down to the
three-n typo in `annnounce_info_list_num`. The PES 2013 binary builds both
names, which is independent corroboration of a field this project had only ever
seen by probing a live 2021 server.

## What the binary gives up for free

`strings` on `pes2013.exe` yields the whole vocabulary: 438 `CMD_` names, the
five `svrtype` values, the URL-list kinds, and the per-command error codes as a
table of command-and-code pairs. It also settles a question the server list
raised, which is whether this generation indexes lists or nests them. It does
both. `svrlist` and `ulist` exist as bare names and are nested literals;
`ilist`, `bklist`, `privInfo`, `player_list`, `lobby_list`, `smlist` and about
fifteen others exist only as `name[`, which is the indexed form built at
runtime. So a list's spelling is per-list and cannot be inferred from another.

`NTL 1.4.8g-Windows` is the library version here, against 1.8.4c in PES 2017,
and the GateInfo response vocabulary is identical across both:
`STATUS`, `API_STATUS`, `LOG_ACTIVE`, `SERVER_TIME`, `PUT_LOG_URL`.

## Where it stops now

Historical: superseded by docs/pes2013-protocol-shapes.md and docs/titles.md.

After the URL list the client opens a connection to the address that list named
and sends nothing on it, holding it open. No request reaches the asset service,
which answers every method and path it is given, so this is not a reply it is
waiting for. That is the next thing to find.

## The asset fetch is TLS because the client asks for TLS

The connection the client opens after the URL list and appears not to use is
carrying a TLS ClientHello. It was invisible for a while because the service on
the other end speaks plain HTTP and answers a handshake record with nothing at
all, so the capture showed a connection with no request on it.

Two things are settled about it:

- **The client uses TLS whatever the list says.** The URLs it was given began
  `http://`. Advertising them as `https://` instead changes nothing, in either
  direction, which rules the scheme out as the thing that decides.
- **The certificate is not rejected on the wire.** Terminating TLS in front of
  the asset service completes the handshake - ClientHello, ServerHello with
  certificate, key exchange, both Finished messages - and the client sends no
  alert and does not close. It simply never sends a request.

Both of those turned out to be the certificate, and the client says so once it
is asked. The WinINet trace answers in four lines what a day of guessing did
not:

    wininet:HttpOpenRequestA (..., "GET", "/eula/pes", ..., 0x80800000, ...)
    wininet:netconn_verify_cert verifying L"127.0.0.1"
    wininet:netconn_verify_cert CERT_E_CN_NO_MATCH  ->  failed 12038
    wininet:HTTP_HttpSendRequestW failed to upgrade to secure connection

`0x80800000` is `INTERNET_FLAG_RELOAD | INTERNET_FLAG_SECURE`. **The client
sets INTERNET_FLAG_SECURE itself**, which is why the scheme in the URL list
decides nothing: it is not reading the scheme. What it reads is the port, see
the next section.

Then two certificate rules, each reported distinctly:

- **A DNS subjectAltName has to match the host**, even when the host is an
  address. `CN=127.0.0.1` with `subjectAltName=IP:127.0.0.1` is rejected as
  CERT_E_CN_NO_MATCH (12038): once a SAN exists the CN is ignored, and the check
  reads DNS entries only. `DNS:127.0.0.1` in the SAN is what passes.
- **The issuer has to be trusted by the client.** With the name fixed the next
  failure is CERT_TRUST_IS_UNTRUSTED_ROOT (12045); see a local client-run script.

Both failures look identical from outside, which is why the wire told us
nothing: the handshake completes, no alert is sent, the connection stays open,
and no request ever arrives.

`corpus/pes2013/README.md` records the client completing a TLS handshake against
a certificate for an unrelated hostname, and that has been read as evidence the
client does not check them. It is not. Completing a handshake is the TLS layer
agreeing on keys; the check happens above it, and it failed there too.

## SECURE is decided by the URL's port, not by the client

**READ** from the client image (dump of the running 1.04 client, request
builder at 0xca6300, a second copy of the same sequence at 0x10f7b00). The
function runs `InternetCrackUrlA` on the advertised URL (flags 0x10000000),
connects to the parsed host and port with `InternetConnectA`, and then
computes the `HttpOpenRequestA` flags as:

    flags = 0x80000000 | (nPort == 80 ? 0 : 0x00800000)

The `cmp word ptr [nPort], 0x50 / sete / dec / and 0x800000 / or 0x80000000`
sequence is the whole decision. Neither the scheme text nor a config value nor
a server reply enters it. `nPort` is the explicit port in the URL, or the
scheme's default when there is none (80 for `http`, 443 for `https`).

Consequences:

- A URL whose port is not 80 gets INTERNET_FLAG_SECURE. This server advertised
  `:5001` (and the earlier test used 25001), so every fetch was TLS. That is
  the observation above, and why changing the scheme text changed nothing.
- A URL on port 80 is requested without INTERNET_FLAG_SECURE: plain HTTP, no
  certificate check.
- `https://host/...` with no port cracks to 443 and is secure; `http://host/...`
  with no port cracks to 80 and is plain.

**Patch level (READ/OBSERVED):** the install reports `1.04` in
`CMD_GET_SVRVERSION`, so
a patch difference (reading a) is not needed to explain the difference. The
branch is in the retail code path, not in a patch.

**Hosts-only conclusion (READ, and OBSERVED on the client; the server still needs the gap below closed):** a
server that answers `CMD_GET_URLLIST` with URLs on port 80 makes a hosts-only
PES 2013 player fetch `/eula/pes` and the login URLs over plain HTTP with no
certificate, no executable patch and no `tls = "strip"`. What the server must
do is advertise port 80 and bind its asset service there (`asset_port = 80`).
The gate (15010), account (28011) and menu (28012) ports are the client's own
defaults and need no move. Reading (b) of the three below holds: a server
answer that avoids the TLS fetch; (a) a patch difference and (c) a different
flow are not needed.

| reading | predicts | status |
|---|---|---|
| (a) patch level | a 1.04 client fetches `/eula/pes` plain, ours is older | rejected: ours reports 1.04 |
| (b) server answer | URL port 80 gives no SECURE flag, any other port gives it | matches the code read and the 5001/25001 observation |
| (c) different flow | no `/eula/pes` fetch before login | rejected: the same builder serves every URL kind |

**OBSERVED 2026-10-30 (client run, reading (b) confirmed).** Server with the
advertised asset port 80, plain HTTP, no TLS front; dnshook used for name
resolution only (no `tls`) plus one port move, 80 to 8081, because the asset
listener was bound on 8081 (see below); gate, account and menu at the client's
default ports. a wininet call trace showed `InternetConnectW(L"192.168.0.149", 80, ...)`
and `HttpOpenRequestA(..., "GET", "/eula/pes", ..., 80000000, ...)`: no SECURE
flag, no `netconn_verify_cert`, the server logged the EULA fetch, and the client
went on to the Login screen. The URL scheme in the list was still `https://`
(`https://host:80/...`), so the scheme is irrelevant and no server change to
`http` is needed. The title screen reads Ver. 1.04.

**Server gap (OPEN):** PES 2013's asset service is bound only through the
title's `own_ports` `asset` entry, and `own_ports` may not equal `asset_port`,
so `asset_port = 80` alone advertises port 80 and binds nothing there. The run
used `own_ports = { asset = 8081 }` plus the 80-to-8081 move. A hosts-only
deployment needs the server to bind the asset service on `asset_port` for the
2010-2013 titles; not yet done.

The run that was designed to separate them: server with `asset_port = 80` serving plain HTTP,
`pes-dnshook.toml` with name resolution only (no `tls`, no `ports` entries for
80/5001; ports 15010/28011/28012 are not moved either), and a wininet call trace
or the hook log. (b) predicts `HttpOpenRequestA(..., "/eula/pes", ..., 0x80000000)`
and a 200 with no `netconn_verify_cert`; if the flags still show 0x80800000, the
read missed a second site. Run: see OBSERVED above.

## Where it gets to now

Historical: superseded by docs/pes2013-protocol-shapes.md and docs/titles.md.

With TLS answered and the certificate trusted, a retail PES 2013 goes:

    CMD_GET_SVRLIST / SVRVERSION / SVRTIME / URLLIST      the gate phase
    GET  /eula/pes            over TLS, 200               the terms document
    (the client shows Accept / Do Not Accept)
    "Choose your online settings."
    "There is a new Data Pack available."                 dlc_version mismatch
    the KONAMI ID login screen: Login ID, password, registration code
    POST /pes2013/gameid_auth over TLS                    on submit

and the authentication request is, in full:

    Content-Type: application/x-www-form-urlencoded
    konami_id=tester&passwd=<32 hex>&type=0&remote_addr=192.168.0.149

`passwd` under `type=0` is the **MD5 of the password, lowercased**, hex
encoded. An earlier note here said no MD5 construction reproduced it and
pointed at the `aes_password` constant instead; that was wrong, and it was
wrong because the password field contained truncated garbage at the time - the
harness was sending the letter "A" as the pad's confirm button, so the dialog
closed partway through typing. With a correctly filled form the digest matches
on the first try. This server has no reason to verify a password anyway; what
it needs is the shape of the **reply**, which nothing here has seen.

The Data Pack prompt is ours: `CMD_GET_SVRVERSION` answers `dlc_version="1.07"`
from a built-in default while this client has an older pack. Echoing the
client's own versions, the way the 2021 profile already does, would stop it.

## What the authentication endpoint is asked, and what is still unknown

The client posts to the `GAMEID_AUTH` URL twice over, with the password carried
two different ways, and the binary names both:

    konami_id=<id>&passwd=<32 hex>&type=0&remote_addr=<address>
    konami_id=<id>&passwd=<plaintext>&type=1&remote_addr=<address>

`type=0` and `type=1` are the `PASS_AES` and `PASS_PLAIN` the client carries
beside `password_type`, and both were observed from the same client on the same
screen - so the type is the client's choice per attempt, not a server setting.
The 32 hex characters of the `type=0` form are one AES block, and no MD5 or
SHA-1 construction over the password reproduces them.

The credentials then go to the **ACCOUNT** service as `CMD_AUTH_GAMEID`,
carrying `gameid`, `gameid_password`, `password_type`, `otp_password`,
`remote_addr`, `gameid_url_num`, `gameid_url`, `loginid` and
`loginid_password`. Its failures are `ERR_AUTHGID_URL`,
`ERR_AUTHGID_SSLEXPIRE`, `ERR_AUTHGID_AUTH`, `ERR_AUTHGID_SSLETC` and
`ERR_AUTHGID_ETC`.

**The reply format is still not settled.** A `text/plain` ASCII body whose first
line carries the outcome - `1` then the game id then a credential, LF separated,
against `0\n\n\n` for a refusal - served with HTTP 200 and the right content length
over a certificate the client verifies, does not get the client past the screen: it
reports "Server certificate verification error", which is its text for one of the
`ERR_AUTHGID_SSL*` codes and is demonstrably not about the certificate, since
`netconn_verify_cert` passes and the body arrives. That layout also reads
`game_id` and `game_id_password` where this client posts `konami_id`, `passwd`
and `type`, so it is a different variant of the endpoint.

## A URL list of `http://` entries stalls the client

A retail client pointed at a gate on port 15010 (where an unmodified PES 2013 looks)
gets four commands in - `CMD_GET_SVRLIST`, `CMD_GET_SVRVERSION`,
`CMD_GET_SVRTIME`, `CMD_GET_URLLIST` - and, when every URL in the list is `http://`,
then stops with "an unexpected problem has occurred while communicating with the
PES2013 server", its `ERR_CLIENT_SVRFORMAT`, without opening a single connection to
the HTTP host the URL list names.

The client sets `INTERNET_FLAG_SECURE` on these requests when their port is not 80
(see "SECURE is decided by the URL's port"), so it will not fetch URLs built from a
plain HTTP port with the scheme fixed to `http`.

This project's own server takes the client further: past the URL list,
through the terms, and to the KONAMI ID login screen. The remaining unknown -
what that endpoint must reply - has to come from the client's own parser. The
error vocabulary is the lever: `ERR_AUTHGID_URL`, `ERR_AUTHGID_SSLEXPIRE`,
`ERR_AUTHGID_AUTH`, `ERR_AUTHGID_SSLETC` and `ERR_AUTHGID_ETC` are distinct
strings, so finding where each is set in the binary says what each check is.

## What the authentication failure is not

Three candidates are eliminated, each by an experiment against the retail
client:

- **Not the reply body.** Serving the success form `1\n<id>\n<credential>\n`
  and the failure form `0\n\n\n` produces the *same* message on screen. A
  client that parsed the body would distinguish those, so it is not getting
  that far.
- **Not the content type.** `text/plain` and
  `application/x-www-form-urlencoded` behave identically.
- **Not the certificate, despite what the message says.** The
  client's certificate verification passes silently, the POST returns 200, and the body
  arrives with the right content length - all visible in the WinINet trace.

So "Server certificate verification error" is a label on a state reached for
some other reason, and the next thing to test is the one field the client has a
dedicated error for and that this server still gets wrong: `ERR_AUTHGID_URL`
exists, and the URL list advertises `GAMEID_AUTH` as `http://`. The client sets
`INTERNET_FLAG_SECURE` on the request whatever the scheme says (it reads the
port, not the scheme), but nothing has
yet tested whether it *also* requires the advertised URL to say `https`.


## The login form, and what it requires

Three fields are mandatory and the client says so before touching the network:
"You have not provided sufficient information. Please note that you need your
Login ID, KONAMI ID password and Registration code to login to online mode."
Earlier attempts only got a request out because stray keystrokes had landed in
the Registration Code field and satisfied the non-empty check.

With all three filled, the request is:

    konami_id=tester&passwd=<md5 of the password>&type=0
      &otp_password=<the OTP field, when filled>&remote_addr=<address>

The `otp_password` appears only when the One Time Password field has content,
which is what its name suggests and is worth knowing because it changes the
request shape without changing the screen.

Driving that form from the harness needs two facts about it. Confirming a field
**auto-advances** to the next one, so there is no DOWN between fields; adding
one puts the password into the Registration Code. And the list **wraps** rather
than clamping, so there is no "press UP repeatedly to reach the top".

## Ruled out: the advertised scheme

Advertising the URL list as `https` rather than `http` changes nothing about
the authentication failure. The client accepts the https list and carries on
normally - it is the truthful thing to send, since the client fetches over TLS
either way - but it is not what `ERR_AUTHGID_URL` is about. That makes four
eliminated causes: reply body, content type, certificate, and now scheme.


## What the client says `gameid_auth` answers with

**Read out of a memory dump of `pes2013.exe`, 2026-09-16.** No capture of this
endpoint exists - Konami's is gone - so the names come from the binary instead. Not from the file:
this title's `.text` is packed, entropy 8.00, and the names had to be read out of
the running process. See "Reading a packed client" below. They sit together in the client's
string table beside `CMD_AUTH_GAMEID`:

    gameid  gameid_password  password_type  otp_password  remote_addr
    gameid_url_num  gameid_url

with two values named next to `password_type`:

    PASS_PLAIN   PASS_AES

and two of its failures, `ERR_CLIENT_OPTFORMAT` and `ERR_AUTHGID_SSLEXPIRE`.

`PASS_PLAIN` beside `PASS_AES` is worth drawing out on its own, because this
project has already been wrong about it once: an earlier session concluded the
password was AES rather than MD5, and it was not. The client supports both and
**the server says which**, in `password_type`. A deployment that is not Konami
has no key to encrypt the other one under, so it says `PASS_PLAIN`.

This endpoint was advertised in the url list and answered with a **404**: the
server told the client where to authenticate and then refused it. It is now
answered. The field names are observed; the **framing is inferred** - the
request arrives form-encoded, so the reply is written the same way, which is the
assumption that adds least. It may be wrong the way PES 2017's first three
authentication replies were wrong, and if it is, the client names a code and the
method in `CONTRIBUTING.md` says what to do with it.

Extracted with the same approach as PES 2017's schema, which does not port to
this title wholesale - there are no generated codecs here - but the idea does:
`docs/pes2017-command-schema.md` has what carries over and what does not.


## Reading a packed client

`pes2013.exe` ships packed: `.text` has an entropy of 8.00, the maximum, and the
entry point at `0x13f7de0` is a stub outside it. Only `.rdata` is readable in the
file, which is why the command names and the command/error table can be
extracted from it and why **no field name has a single cross-reference** - the
code that references them does not exist until the stub has run.

`tools/dump-packed-image.py` and the recipe below read it back. Measured on the
running game: `.text` entropy **8.00 in the file, 6.50 in the dump**, with real
instructions and MSVC `int3` padding at `0x401000`, and every field name that
had no references in the file having exactly one in the dump.

**Getting permission to read it is the fiddly part.** Yama's restricted ptrace
(`/proc/sys/kernel/yama/ptrace_scope` = 1) lets a process trace only its own
descendants. A gdb started beside the game is a sibling and is refused, and
`/proc/<pid>/mem` is refused for the same reason. The way through needs no
privilege: have the launching shell **`exec` gdb**, so gdb inherits that shell's
pid and is therefore already an ancestor of the game it launched.

    sh "$SP/launch-pes13.sh" "$PREFIX" "$GAME/pes2013.exe" &
    sleep 70
    exec gdb -batch -x dump.gdb     # gdb now has this shell's pid

with `dump binary memory <file> 0x400000 0x1500000` in the command file, and the
settings every gdb session here needs: `auto-solib-add` off before
attaching, and the runtime's own signals passed through.

## What the dump already says about the credential

The names above are not where this first assumed they were. At `0x6331a2` the
client **builds** its `CMD_AUTH_GAMEID` message, writing `gameid`,
`gameid_password`, `password_type` and `gameid_url_num` out of a credential
struct it already holds, through two setters: `0x589740` for text and `0x589780`
for numbers. `PASS_PLAIN` and `PASS_AES` are chosen there by the client, from its
own state, not echoed from a server.

So those are the credential's field names, going **out** over TCP. Whether the
HTTP reply that fills the struct spells them the same way is not established.
The next thing to read is what writes `[struct+0x72]` and `[struct+0x273]`, which
is where `gameid` and `gameid_password` are taken from, and the dump now makes
that a readable question rather than an unanswerable one.

## The test certificates did not cover the names the client asks for

Recorded because it is a real defect in the local setup and because fixing it
did **not** clear the stall, which is worth knowing before someone spends a
session on it again.

The client reaches six hostnames through `pes-dnshook.toml`:
`pes13-pc-gate.winning-eleven.net`, `ntl.konamionline.com`,
`info.service.konamionline.com`, `pes13pcstun-e.winning-eleven.net`,
`id.konami.net` and `my.konami.net`. The certificates in use covered none of
them: `ntl-cert.pem` carried `CN=ntl.konamionline.com` and **no
subjectAltName at all**, and `asset-cert.pem` carried
`DNS:127.0.0.1, DNS:localhost` only. By the rule two sections above - once a
SAN exists the CN is ignored and only DNS entries are read - every TLS fetch
by hostname was being served a certificate for a different name.

That produces exactly the signature described there: the handshake completes,
no alert is sent, and no request ever arrives. It is indistinguishable from
the working case without reading the certificate.

A certificate carrying all six names as DNS entries, trusted in the prefix
with a local client-run script, makes all three hostnames
validate (`curl --cacert --resolve` returns 404 rather than a TLS error). The
client still does not dial 15010, so the name mismatch was a genuine fault
and not the one that stops the online attempt.

## What the online attempt looks like when it fails

Both entry points fail identically, which says the cause is upstream of the
mode choice:

- `MATCH -> RANKING MATCH` and `MATCH -> FRIENDLY MATCH LOBBY` both end on the
  notice screen, rendering `info_en.txt` verbatim with only Back.
- The gate on 15010 is never dialled. The same `pes-dnshook.log` contains an
  earlier session that did dial it, twice, so the difference between those two
  runs is the thing to find. That comparison is the next step, and it is a
  diff within one file rather than a new experiment.

### The gate socket is never opened, and the hook log says so precisely

`pes-dnshook.log` separates the sessions that reached the gate from the ones
that do not, by one line:

    redirected a run-time lookup by ordinal 4

`ws2_32` ordinal 4 is `connect`. The client resolves it through
`GetProcAddress` by ordinal when it is about to use the raw socket, and the
correlation across the whole log is exact: every session that logged it dialled
15010 (between 6 and 16 times), and no session without it dialled the gate at
all. The failing sessions still log ordinal 52, `gethostbyname`, and still
resolve the gate's name - they simply never open the socket.

What the two shapes look like, both at process start:

    working:  ordinal 52 -> gate name resolves -> ordinal 4 -> connect 15010
    failing:  ordinal 52 -> gate name resolves -> info.service resolves -> connect :80

So the client decides against the gate *after* resolving its address and
*before* opening a socket, and then fetches the notice file instead. The
decision is local to the client; nothing this server sends is involved,
because at that point it has been sent nothing.

Ruled out by experiment, each against the retail client:

- **The certificate names.** Fixed properly (see above) and the behaviour did
  not change.
- **A `SERVER_TIME` past the 2018 sunset.** `GateInfo` answered with
  2018-05-16 rather than the current clock, which is the candidate written for
  exactly this symptom. No change, and the client did not re-post `GateInfo`
  on the runs that mattered.
- **TLS on port 80.** The client speaks *plain* HTTP there: with a plain
  server its `info_en.txt` fetch is logged, and with a TLS server nothing
  arrives at all. Port 80 is not the problem.

The next thing to read is the client's own code around that decision, not
another server-side experiment. The lever is the same as always: find what is
checked between the name resolution and the `connect`, in the dump that
`tools/pes2013-command-schema.py` already works from.

### The gate address selection, and the GateInfo parser, read from the client

Both were read out of a memory dump widened to `0x400000-0x1B00000`; the
earlier `0x1500000` dump stopped below the globals and the string pool these
use, which is why they read as empty and looked absent.

**Gate address selection, `0x553f42`.** A four-way jump table (`0x554304`) on a
region global at `0x169df14`, whose accessors are `0x113a1a0` (get) and
`0x113a1b0` (set, clamping anything >= 4 to 0). The region is chosen by
comparing a string against `US`, `UM` and `CA` at `0x1240a60`.

    case 0,1,2,default:  push 0x20, push <gate hostname>, ebp = 0x3aa2
    case 3:              push 0,    push "",              xor ebp,ebp

`0x3aa2` is 15010. Case 3 is the "no gate" branch: empty host, port zero.
**The live value of that global, read out of the running client, is 1**, so the
gate case is taken and the address it builds is correct. The failure is not
here, and the port-zero connects in the hook log are something else.

**The GateInfo response parser, `0x4b3e60`.** It reads `STATUS`, `API_STATUS`,
`LOG_ACTIVE`, `SERVER_TIME` and `PUT_LOG_URL`, and its contract is:

    STATUS must equal 0xc8              else 0x0E000004
    two parsed values must be non-zero  else 0x0E000002
    PUT_LOG_URL must be non-null        else 0x0E000002
    strlen(PUT_LOG_URL) < 0x100         else it is simply not copied

and on success it copies the URL to `0x19ec418` and sets the caller's `+0x58`.

**`SERVER_TIME` is stored to `0x19ec518` and compared against nothing here.**
Whatever enforces the 2018 sunset does so somewhere else, so answering this
endpoint with a pre-sunset clock cannot affect this decision. That experiment
was testing a mechanism this code does not contain.

The NTL error vocabulary is small enough to list, and each is a literal moved
into `ebp` at its failure site: `0x0E000000` (`0x14724bf`), `0x0E000001`
(`0x4c15b9`, `0xd13d19`), `0x0E000002` (`0x4b3f3c`, `0x4b3f53`, `0xd19eae`,
`0xd19f48`), `0x0E000003` (`0xd19e70`), `0x0E000004` (`0x4b3f16`, `0x4b6cc6`,
`0x4b6da7`, `0x4b6f64`, `0x4b722a`), `0x0E00000A` (`0xd19ecf`).

### The gate session's state machine, and where the notice screen comes from

`0x590850` is the gate session's step function, virtual slot 10 of the class
whose vtable is `0x140cce0` (constructor `0x55d390`). It switches on a state
word at `this+0x18` through a jump table at `0x590f80`, and `0x57cd70` is "set
next state". Nineteen states, plus `0x1869e`, which this file originally called
the error state. It is not one: 72 functions assign it and 50 compare against
it, and the common request template reaches it on success. It means "this step
machine has finished". See `docs/pes2013-protocol-shapes.md`.

The part that matters:

    state 1  builds CMD_REG_SVRLIST from the bootstrap gate address
    state 2  waits for it; on failure -> error state 0x1869e
    state 5  builds CMD_GET_SVRLIST with timeout, svrtype="GATE", lang
    state 6  waits for it:
               success                      -> state 3
               failure, [this+0x6f1] != 0   -> error state 0x1869e
               failure, [this+0x6f1] == 0   -> state 7
    state 7  builds the notice URL and fetches info_en.txt

**The notice screen is reached from exactly one place: `CMD_GET_SVRLIST`
failing in state 6.** It is not a generic "no network" screen and it is not
reachable from the earlier states, which go to the error state instead. So
seeing it means the client believes it sent `CMD_GET_SVRLIST` and did not get
an answer it accepted. The error recorded on that path is `0x045A0003`.

**`CMD_REG_SVRLIST` is local, not a request to us.** `0x553f20` concatenates
the client's own bootstrap server list - `=[{`, `svrtype`, `="`, `GATE`,
`",svraddr="` and the hostname chosen by region - with the port from
`mov ebp,0x3aa2`, and registers it. That is how the client knows where its
gate is before it has talked to anything, and it is the same nested-literal
grammar this project already implements.

So the ordering in the working hook log is explained: the gate is dialled at
process start because state 5 runs then, long before any menu is entered.

What is still unexplained is why the send in state 5 never opens a socket. The
lever for that is `0x045A0003`, recorded at `0x5898c0` on the state 6 failure
path, and the pair of predicates state 6 polls: `0x588e40` (has the exchange
finished) and `0x589650` (did it fail).

### Why no socket is ever opened: NTL is never initialised

The gate session does not use a bare socket. `0x588e40`, the "has the exchange
finished" predicate state 6 polls, goes through `0x58f0d0` to `0x10f9db0` and
`0x10fa110` - the NTL library, which occupies `0x10fxxxx` and names its own
source files (`..\NTL\ntl\NtlHelper.cpp`). The session holds an NTL handle at
`this+0x3c`. `0x589650`, the companion predicate, compares the reply's `result`
against `NOERR`, so an absent reply reads as a failure.

NTL initialises itself by POSTing `GateInfo.php`. `0x10e340a` is the only
reference to `http://ntl.konamionline.com/ntl/api/GateInfo.php`; the routine
around it copies that URL, reads the same region global the gate address uses,
and appends `titleCode` (`PES2013`) and a per-region locale, which is exactly
the body observed on the wire.

The parser's two outputs are globals, and **both were read out of a client that
had just failed into the notice screen**:

    PUT_LOG_URL copy at 0x19ec418 -> "" (empty)
    SERVER_TIME      at 0x19ec518 -> 0

The parser writes the first only on success and the second unconditionally from
the response. Both being empty means **the GateInfo exchange never completed**,
so NTL has no transport, so `CMD_GET_SVRLIST` fails the instant it is sent,
with no connection attempted - which is why the hook log shows the gate's name
resolved and no `connect` after it, and why the notice appears.

The chain, end to end:

    GateInfo never completes
      -> NTL uninitialised
        -> CMD_GET_SVRLIST fails immediately in state 6
          -> state 7 fetches info_en.txt
            -> the notice screen

This is a client-side precondition, not a reply this server gets wrong. A
capture from 15:58 shows the same client posting `GateInfo.php` successfully
with `{"titleCode":"PES2013","locale":"US","version":"1.04","extra":""}`, so
the POST is reachable; what stops it being issued in the current runs is the
next thing to read, and the entry point is the routine at `0x10e340a`.

### NTL's init chain, and exactly how far the client gets

Read from the image plus a heap dump (`0x1cd00000-0x1ce00000`) taken from a
client that had just failed into the notice screen. The NTL objects live on the
heap around `0x1cde5000`, which is why an image-only dump cannot show them.

NTL initialises through a four-step chain at `0x10e3600`, each step aborting the
rest on failure:

    call 0x10e2d20    configure STUN
    call 0x10e3300    POST GateInfo.php
    call 0x10e2ce0
    call 0x10e2b70

`0x10e2d20` copies the STUN hostname into `0x19ebe88` and writes the STUN port
`0xd96` (3478) to `0x19ec188`. The port write is unconditional - it happens
even when the hostname is empty or too long to copy.

`0x10e3300` is the GateInfo POST. Its own guard is `ds:0x19e8648`, and if that
is null it sets error 5 on the request and returns without sending anything.

**What the live state says:**

    0x19ebe88 (STUN host)        ""      <- step 1 never ran
    0x19ec188 (STUN port)        0       <- and its unconditional write never ran
    0x19e8648 (GateInfo guard)   live pointer, so that guard would have passed
    0x19ec418 (PUT_LOG_URL)      ""      <- GateInfo never completed
    0x19ec518 (SERVER_TIME)      0

The session object itself **was** created. `0x10f90a0` builds it, guarded by a
byte at `this+0x11` and by the same `0x19e8648`; both pass in the live client
(`[mgr+0x11]` is 1), and it wrote its own marks: `[mgr+0x80] = 5` exactly as
`0x10f90fe` does, and a local port at `[mgr+0x86]` (5739 in this run, matching
the source port our STUN server logs). `[mgr+0x7c]`, the error field its
callers set to 6 or 7 on failure, is **zero**.

So the NTL manager exists, is enabled, records no error, and sits at state 5 -
and the init chain that would configure STUN and fetch GateInfo was never
entered. The gap is between the session being created and slot 3 of its vtable
(`0x153140c`, the chain at `0x10e3640`) being called. That is the next read.

### What a debugger says, and where the static reading was wrong

Attached with gdb (the launching shell `exec`s gdb, so Yama allows it) with
breakpoints armed 18 seconds after launch, confirmed before NTL exists: at
attach, `0x19e8634` and `0x19e8648` are both null and the STUN globals are
empty, so nothing had initialised yet.

Driving into online mode then gives, live:

    gate states: 0, 1, 2, 2, 5, 6 x1147, 7, 8 x5, 99998

which is the state machine exactly as read statically: register the bootstrap
server list, send `CMD_GET_SVRLIST`, poll, time out, fetch the notice, error.

**Three NTL entry points never fire at all**: session-create `0x10f90a0`, the
STUN configuration `0x10e2d20`, and the `GateInfo.php` POST `0x10e3300`. Zero
hits across the whole run.

**But the transport exists.** `0x10f9db0`, the "get transport" call the poll
goes through, is hit continuously and the request handles it yields are 1, 2, 3
and 4 - valid ids, not the `-1` that would mean "no handle". So requests are
created and polled; they simply never complete, and no socket is ever opened.

That corrects the previous section. Empty GateInfo globals are real, but they
are **not** what stops the gate: the gate never waits on NTL's session at all.
The request is queued against a transport that has no connection, and the 1147
polls are it timing out. The gap is one vtable slot: `0x15311ac`, holding
`0x10f6cc0`, which is what would call `0x10f90a0` and bring a session up.

**This is not the TLS gate.** The certificate work was a genuine fix to a
genuine fault and changed nothing here, and the failing path never reaches a
handshake: the STUN configuration step is purely local, writes its port
unconditionally, and still never runs.

### The services must not be on loopback

NAT traversal cannot work from `127.0.0.1`, and this generation's NTL layer is a
NAT-traversal library. Pointing the client's hostnames at loopback is therefore
not a neutral convenience; it stops NTL before it starts.

The STUN rule already pointed at a real interface address, but the gate, the NTL
endpoint and the information service did not, and the gate proxy was bound to
`127.0.0.1` only, so it could not have answered a non-loopback address even if
asked. Every other service already bound `0.0.0.0`.

With the gate proxy rebound to `0.0.0.0` and

    pes13-pc-gate.winning-eleven.net -> <LAN address>
    ntl.konamionline.com            -> <LAN address>
    info.service.konamionline.com   -> <LAN address>

the client's behaviour changes measurably for the first time in a long series
of runs:

    STUN binding requests   0  ->  6 per run
    GateInfo.php POST       never  ->  posted, with
                            {"titleCode":"PES2013","locale":"US","version":"1.04","extra":""}

So NTL now initialises. The client still falls to the notice screen afterwards,
and the gate on 15010 is still not dialled, so this is a step rather than the
fix - but it is the first change that moved the client at all, and it explains
why earlier runs showed NTL's entry points never being reached.

**A caveat for anyone tracing this.** Under gdb the run diverges: STUN still
fires but `GateInfo.php` is not posted, and the NTL breakpoints stay silent.
The breakpoints stop every thread briefly and that is enough to change what
happens, so conclusions about NTL drawn under the debugger need confirming with
a clean run.

### GateInfo's reply is `KEY: value` text, not JSON and not hex

The request misleads. The client posts

    POST /ntl/api/GateInfo.php HTTP/1.1
    User-Agent: NTL HttpModule/0.1
    Content-Type: application/x-www-form-urlencoded; charset="utf-8"

    req=<hex of {"titleCode":"PES2013","locale":"US","version":"1.04","extra":""}>

so the obvious guess is to answer in the same encoding. That guess is wrong and
cost a long time. The reply parser is `0x4b39f0`, and it is line oriented:

    0x23 '#'   starts a comment, skipped to end of line
    0x3a ':'   separates a key from its value
    0x20 ' '   any number are skipped after the colon
    value ends at CR, LF or NUL

So the answer is plain text, one `KEY: value` per line:

    STATUS: 200
    API_STATUS: 200
    LOG_ACTIVE: 1
    SERVER_TIME: <unix seconds>
    PUT_LOG_URL: http://<host>/ntl/api/PutLog.php

Hex-encoded JSON leaves the parser finding no `STATUS` at all, which is
reported as `0x0E000004`, and NTL never initialises.

**How we know it is right, rather than merely plausible:** with this reply the
client immediately POSTs `/ntl/api/PutLog.php`. It can only know that URL by
having parsed `PUT_LOG_URL` out of the reply and copied it to `0x19ec418`, so
the POST is proof the parse succeeded.

### NTL then tells us everything, because we asked it to

`LOG_ACTIVE: 1` turns on NTL's own diagnostics, and it uploads them to the
`PUT_LOG_URL` we just gave it, as `type=pds&prefix=...&dat=<hex>`. Decoded,
that is a full trace naming its own source files, and it is by far the best
diagnostic this title has offered:

    ${"libVer":"1.4.8g-Windows"}
    ${"natType":0x10300010}
    ${"hostAddress":"192.168.0.149:5730"}
    ${"reflexiveAddrStr":"192.168.0.149:5730"}
    UPnP Discovery [ Search ][ TIMEOUT ] x3, then CreateNtlPortContext ret OK
    SendStunMsg/RecvStunMsg for MappingTestIA, FilteringTestI, FilteringTestII
    all answered SUCCESS_RESP by [ SOFTWARE ][ pes-server ]

NAT discovery completes. So the client's whole NTL layer is now healthy, and
`LOG_ACTIVE` should stay on: anything that fails after this point will be
described by the client in its own words.

What still does not happen is the gate. 15010 is contacted on neither TCP nor
UDP, with a listener on both.

### The gate address is resolved and then never used

Isolated by pointing the gate's hostname at an address nothing else uses
(`172.30.0.1`, with the gate listener reachable there) while the other services
stayed on the LAN address. Sampling every socket the process holds, twice a
second, for a whole online attempt:

    tcp  192.168.0.149:41870 -> 192.168.0.149:80      the HTTP services
    udp  0.0.0.0:1900                                 SSDP, for UPnP discovery
    udp  0.0.0.0:5730                                 NTL
    udp  127.0.0.1:* -> 127.0.0.53:53                 DNS
    udp  192.168.0.149:*                              NTL's ephemeral ports

**Nothing ever touches the gate's address**, on any port, TCP or UDP, while the
hook log for the same run shows `pes13-pc-gate.winning-eleven.net -> 172.30.0.1`.
So the name is resolved and the result is discarded: the failure is between the
lookup and the socket, and it is not a connection that is refused or times out,
because no connection is attempted.

Two instruments that did **not** work here, recorded so they are not retried:

- **Breaking on `gethostbyname` in gdb.** gdb resolves the symbol in the
  host-side `ws2_32` (`0xf5b05d80` in one run), but the game calls the PE-side
  thunk, so the breakpoint never fires even though the hook logs the lookup.
- **`RtlCaptureStackBackTrace` inside the hook.** Added to log which code asked
  for a name and which asked to connect. It returns no usable frames in this
  32-bit build, which omits frame pointers. The code is left in place because it
  is correct and costs nothing; a working version needs a different unwind.

### Tracing this client: use addresses, and become gdb

a gdb session is the recipe, written down because it was
rebuilt from scratch more than once in a single session.

Four things it encodes, each of which fails differently when left out:

- **Yama.** `ptrace_scope=1` allows tracing only descendants, so a gdb started
  beside the game is refused. The launching shell **execs** gdb, which makes
  gdb the ancestor. No privilege needed.
- **Break on addresses, never on names.** `break *0x590850` fires. `break
  gethostbyname` never does: gdb binds the symbol in the host-side `ws2_32`
  while the game calls the PE thunk. Hours were lost concluding "it cannot be
  breakpointed" from that one failure, when address breakpoints had already
  been working in the same session. The image is not relocated, so addresses
  from a dump are used verbatim.
- **Signals passed through** (SIGUSR1/2, SIGSEGV, SIGPIPE, SIG33/34), or gdb
  stops constantly on the runtime's own housekeeping.
- **`set auto-solib-add off` before attaching**, or gdb segfaults walking the
  process's module list.

And one caveat that changes conclusions rather than convenience: **breakpoints
perturb timing**. PES 2013's NTL handshake completes in a clean run and does not
under breakpoints, so a network-stack conclusion drawn under gdb has to be
confirmed without it.

Things that do **not** work for getting a caller here, both tried: gdb symbol
breakpoints (above), and `RtlCaptureStackBackTrace` inside the hook, which
returns no frames in this 32-bit build.

### The facts on the gate, and what they imply

Established by tracing the running client and sampling its sockets, not by
reading alone:

1. The gate state machine runs `0,1,2,2,5,6 x~1000,7,8,99998`. State 7 is the
   notice screen; 99998 is `0x1869e`, the error state.
2. **`CMD_REG_SVRLIST` succeeds** - state 2 fires twice and moves to state 5,
   and success means `0x589650` saw `result == "NOERR"`.
3. State 5 builds `CMD_GET_SVRLIST` with `timeout`, `svrtype="GATE"` and `lang`.
   `0x5510e0` supplies the language and returns `"EN"`; it is **not** a server
   list reader, and an earlier note here saying otherwise was wrong. The
   function ends at the `int3` padding at `0x55112c`, and the `server_num` and
   `svrlist` reads at `0x5511f9` belong to the next function along, which parses
   a *reply*.
4. State 6 polls about a thousand times and then fails, so it times out rather
   than being refused.
5. **No socket is ever opened to the gate**, on any port, TCP or UDP. Isolated
   by pointing the gate's hostname at an address nothing else uses and sampling
   every socket the process holds twice a second for a whole attempt.
6. The gate's hostname *is* resolved in that same run.
7. The message objects hold live transport handles: `0x58f0d0` reads 1, 2, 3, 4
   at `[this+0x3c]`, never `-1`, and the transport getter returns non-null.
8. NTL is healthy: GateInfo accepted, NAT discovery complete.
9. A session that reached the gate logged `ordinal 4` - `GetProcAddress` of
   `connect` - immediately before dialling 15010. Runs that fail never log it.

**What follows.** Points 2 and 5 cannot both be true of a network command:
nothing can be answered `NOERR` off a network that was never touched. So the
client has a **local completion path**, and `CMD_REG_SVRLIST` takes it.
`CMD_GET_SVRLIST` uses the identical submit mechanism and times out, so the
difference is in how a submitted message is routed, not in the message, the
address, or anything this server sends.

Point 9 says the client is not failing to connect - it never enters its socket
layer at all. That lookup happens once per process, so its absence means the
socket-creating code is never reached.

**The hypothesis this leaves**, and the next thing to test: the registration
completes without storing a usable GATE entry, so the dispatcher has no
destination for a `svrtype="GATE"` command, and the request waits out its
timeout without a socket ever being created. That predicts everything above,
including point 9.

### The client's command dispatcher is an if-else ladder over 18 job names

`0x10fa170` is the dispatcher. It takes a command name and walks a chain of
inline string comparisons, each arm allocating a handler object of its own size
and constructing it; the fallthrough at `0x10fada5` releases the lock and
returns **-1**, so a name it does not recognise is not dispatched at all.

The eighteen names, in the order compared:

    CMD_AUTH_GAMEID          CMD_COMMON_SENDRECV      CMD_COMMON_WATCH
    CMD_COMMON_REQWATCH      CMD_COMMON_REQWATCHL     CMD_COMMON_HTTP
    CMD_COMMON_HTTP_JFW      CMD_DISCONNECT           CMD_DOWNLOAD_AD
    CMD_GET_HTTP             CMD_GET_MYPLATFORMID     CMD_GET_RANKING
    CMD_LOGIN                CMD_REG_SVRLIST          CMD_SEND_PCSPEC
    CMD_START_QUICKMATCH     CMD_START_QUICKMATCH_NTL CMD_CONNECT_SVR

Three of these explain things that were puzzling:

- **`CMD_REG_SVRLIST` is in the list**, which is why it completes with
  `result=NOERR` while no socket exists. It is handled inside the process. That
  was the fact that could not be reconciled with a network command.
- **`CMD_COMMON_SENDRECV`** is the generic request/response job, so an ordinary
  command like `CMD_GET_SVRLIST` is not dispatched under its own name; it is
  carried by one of these jobs. That is why searching for a handler keyed on
  `CMD_GET_SVRLIST` found nothing.
- **`CMD_CONNECT_SVR`** is the job that opens a connection to a server, and it
  is the one name in the list that **no code in the image ever builds**: the
  string at `0x1501db8` is compared at `0x10fad21` and pushed nowhere.

So the shape of the remaining problem is: a `SENDRECV` job needs a connection,
`CMD_CONNECT_SVR` is what makes one, and nothing observed so far issues it.
Whether the gate session is supposed to issue it, or something issues it on the
session's behalf once a server list entry exists, is the open question - and it
is a question about the client's own sequencing, not about anything this server
returns.

This is also the "set of if-else statements" the shape of the binary was
predicted to have, and it is the table to consult before assuming any command
reaches the network at all.

### How a command actually reaches the wire, end to end

Traced through the call graph rather than guessed. Three layers, and the names
in each are different, which is why searching for one command's handler kept
finding nothing.

**1. The game submits a job.** `0x58f280` takes a message and a *job name*,
stores the name on the message, fetches the NTL transport (`0x10f9db0`), calls
the dispatcher and keeps the returned handle at `[msg+0x3c]`, succeeding only
when it is positive:

    assign name -> [msg+4]
    transport = 0x10f9db0();  null -> fail
    [msg+0x3c] = dispatch(transport, name, arg)
    return handle > 0

That handle is what `0x58f0d0` later reads when the state machine polls, and the
values seen live - 1, 2, 3, 4 - mean **dispatch succeeds**. The request is
accepted; it is not rejected at submission.

**2. The job name is not the command.** The single call site reads it from a
table at `0x15e12b8`, twelve bytes an entry, holding only six names:

    CMD_COMMON_SENDRECV  CMD_COMMON_WATCH   CMD_COMMON_REQWATCH
    CMD_COMMON_REQWATCHL CMD_COMMON_HTTP    CMD_COMMON_HTTP_JFW

So `CMD_GET_SVRLIST` travels as the payload of a `CMD_COMMON_SENDRECV` job.
Nothing is dispatched under its own name, and `CMD_CONNECT_SVR` - which the
dispatcher does implement - is **not** one of the six, so the game never issues
it. Whatever opens a connection is therefore inside the SENDRECV handler.

**3. The SENDRECV handler**, constructed at `0x12e3b30` into `0x12c` bytes, reads
`to_port`, `svrtype` (defaulting to `GATE`) and `client` (defaulting to
`no_client`) out of the message, maps `GATE`/`ACCOUNT`/`MENU` to indices 0/1/2
stored at `this+0x20f0`, and rejects anything else as `SvrTypeErr`.

Its outcome is decided by one call, and the mapping is exact:

    call 0x10fe340
      eax == 0            -> NOERR
      eax == 0xffffffdd   -> TimeOutErr           (-35)
      eax == 0xffffffe1   -> ERR_CLIENT_SVRADDR   (-31)
      eax == -102 or -64  -> still pending

**`0x12e1e3a` is therefore the one place worth a breakpoint**: the value in
`eax` there says whether the gate request had no address to send to
(`ERR_CLIENT_SVRADDR`, meaning the registration never produced a usable GATE
entry) or was sent and unanswered (`TimeOutErr`). Those two point at completely
different fixes, and nothing else observed so far distinguishes them.

Measuring it needs a clean drive into the online menu with that breakpoint
armed. Under gdb the client boots slowly enough that a fixed-timing drive
desyncs and never leaves the notice screen, so the drive has to be stepped
against screenshots rather than sleeps.

### The client's own verdict: ERR_CLIENT_SVRADDR

Read out of a clean run - no debugger attached, so nothing was perturbed -
by dumping the process after it fell to the notice screen and looking for a
**runtime** copy of each of the handler's error tokens. The `.rdata` originals
sit at known addresses, so anything elsewhere is a value the client stored:

    ERR_CLIENT_SVRADDR   heap 0x1cd592e0, 0x1cd59528   <- stored
    TimeOutErr           .rdata only
    NoClientErr          .rdata only
    SvrTypeErr           .rdata only

`ERR_CLIENT_SVRADDR` is what `0x12e1e7b` writes when `0x10fe340` returns -31,
and the meaning is exact: **the SENDRECV handler had no address for
`svrtype="GATE"`**. Nothing was sent, which is why no socket is ever created,
why `connect` is never even looked up, and why the gate's hostname is resolved
and then discarded.

This also settles a question that had been open all day: the failure is **not a
timeout**, so it is not this server failing to answer. `TimeOutErr` has no
runtime copy anywhere. Every hypothesis about our replies to `CMD_GET_SVRLIST`
is therefore irrelevant - the command never left the client.

What remains is why the address table is empty when `CMD_REG_SVRLIST`, which
exists to fill it, completes successfully. Its handler is the dispatcher arm at
`0x10fab31`, which allocates `0xdd2c` bytes - large enough to be the server
table itself.

### What the client has, and has not, in memory at the moment it gives up

From the same clean dump that yielded `ERR_CLIENT_SVRADDR`:

- The `CMD_GET_SVRLIST` request exists, fully built, in the heap:

      timeout=20,svrtype="GATE",lang="EN",client="NETCLIENT",msg="CMD_GET_SVRLIST"

- **The gate hostname has no runtime copy at all.** `pes13-pc-gate...` appears
  only at its four `.rdata` addresses, and nowhere in the heap or in writable
  data, while `NETCLIENT` has seven heap copies. So nothing live holds a gate
  address.
- The region selector is 1, the normal branch, so the builder at `0x553f20` did
  produce a real hostname and port 15010 rather than the empty case-3 pair.

**The asymmetry this exposes.** The registration builder emits only
`server_num` and `,server_list=[{svrtype="GATE",svraddr="...",svrport=...}]`.
It sets **no `client` field**. But both halves of the mechanism key on one:

- the registration handler `0x10e90f0` reads `client`, defaulting to
  `no_client`;
- the SENDRECV handler reads `client` too, and the request carries
  `client="NETCLIENT"`.

So an address registered under one client name would not be found under the
other, and the lookup would fail exactly as observed. This is the leading
explanation for `ERR_CLIENT_SVRADDR` and it is **not yet confirmed**: `no_client`
has no heap copy either, which it should have if a registration had been stored
under that name, so something earlier may prevent the entry being stored at all.

Confirming it means reading the address table inside the registration handler's
`0xdd2c`-byte object, which is the next concrete step.

### Correction: the gate entry IS registered

The previous section said the gate hostname had no runtime copy and inferred
that `CMD_REG_SVRLIST` stored nothing. That was an artefact of dumping only one
megabyte of heap. A 32 MB sweep of `0x1c000000-0x1e000000` finds three copies,
and one of them sits in exactly the layout the registration handler's GATE arm
writes:

    obj+0xae   "GATE"                                (svrtype)
    obj+0xc0   "pes13-pc-gate.winning-eleven.net"    (svraddr)
    obj+0x146  15010                                 (svrport)
    obj+0x148  10                                    (userCount)

There is exactly one such slot and it is correct, so **registration works**. The
client knows where its gate is. The `client`-key asymmetry recorded above is
therefore not the explanation either, and both should be read as ruled out
rather than pending.

**Where the verdict actually comes from.** `ERR_CLIENT_SVRADDR` is the -31 that
`0x12e1e3a` maps, and it originates at `0x10fe108`:

    ecx = [edi+4]            the transport sub-object
    edx = [[ecx]+0xc]        virtual slot 3
    call edx                 the resolve/connect step
    cmp eax, 0        -> je, other path
    cmp [esp+0x14], -31
      != -31          -> return -102, meaning still pending
      == -31          -> clean up, [edi+0x4bc] = -1, return -31

So the status is decided inside that virtual call and merely propagated here.
The lookup of a registered address is not what fails; something in the
transport's own resolve or connect step reports -31 while a valid entry exists.
That virtual call is the next thing to read, and it is two levels below where
this search started.

### ERR_CLIENT_SVRADDR is a state, not a failed lookup

`0x10fde50` is the transport's own state machine: it switches on `[this+0x4b8]`
through a five-entry table at `0x10fe1dc`.

    state 0  0x10fdea4
    state 1  0x10fdf7c
    state 2  0x10fdfe6
    state 3  0x10fe07f   creates the transport sub-object
    state 4  0x10fe075   sets the status to -31 and nothing else

State 4 is two instructions:

    mov DWORD PTR [esp+0x14], 0xffffffe1
    jmp ...

so `ERR_CLIENT_SVRADDR` is **a state the machine is in**, not the result of
looking a server up and missing. The status starts at zero on entry, and the
tail at `0x10fe0eb` returns -102 ("still pending") unless it is exactly -31, so
state 4 is the only way that error can be produced.

State 3 is where the transport is built: if `[this+4]` is null it allocates
eight bytes, stores the vtable `0x1530cc0` and a handle of -1, and keeps it at
`[this+4]`.

**That object does not exist.** A 32 MB heap sweep finds **zero** occurrences of
the vtable `0x1530cc0`, so state 3 has never run in a failing session. The only
writes to the state field anywhere in the image - `0x10fda95` and `0x10fe13c` -
both set it to zero; no code writes 4.

So the machine reports "no address" from a state it should not be in, having
never created the transport that would carry the request. What advances it, and
how it reaches 4 when nothing writes 4, is the next thing to read.

### The fix: PES 2013 resolves through `WSAAsyncGetHostByName`

`tools/dnshook` hooked `getaddrinfo`, `GetAddrInfoW`, `gethostbyname` and
`connect`. PES 2013's NTL layer uses none of them. Its resolver, `0x10df320`,
calls a pointer with the signature

    (hWnd, 0x8001, name, buf, 0x400)

which is `WSAAsyncGetHostByName` - `0x400` is `MAXGETHOSTSTRUCT`. Unhooked,
that query went to the real resolver, the domain has been dead since 2018, and
the lookup failed.

What that failure looks like from outside is the whole day's confusion:

- the hook logs the gate's name being redirected, because *WinINet* resolves it
  too, for the HTTP services, and that path was hooked;
- the client still never opens a socket to the gate, because NTL's own lookup
  failed;
- `connect` is never even looked up, because the code that would call it is
  never reached;
- and the client reports `ERR_CLIENT_SVRADDR`, which reads like "the server list
  has no address" but actually means "this name did not resolve".

The transport's state machine at `0x10fde50` says it plainly once decompiled:
case 1 starts the resolve, case 2 checks its result, and both jump to case 4 -
two instructions that return -31 - when it fails. Case 3, which creates the
transport and connects, is never reached.

With `WSAAsyncGetHostByName` hooked the same run produces:

    redirected a run-time lookup by ordinal 103    <- the async resolver
    redirected a run-time lookup by ordinal 4      <- connect, looked up at last
    connecting to <host>:15010   x4

the gate capture grows for the first time, and the client walks the documented
sequence through the terms to **"Choose your online settings."**

**Ordinal 103 is `WSAAsyncGetHostByName`**, and ordinal 52 is `gethostbyname`.
Both arrive with no name, so a hook that matches only on names never sees
either; matching on the resolved address, which this hook already did for the
others, is what makes the ordinal case work.

## "Server certificate verification error" is not about the certificate

The client showed this for four different certificates, including one covering
every hostname and both addresses, signed for `serverAuth` and installed in the
prefix's Root store. It was never a TLS problem. The TLS handshake completed,
the request arrived, and the reply was delivered; `tools/tls-front` logged all
three. The message is simply the label PES 2013 puts on one of the four
`CMD_AUTH_GAMEID` failures, and the failure was in parsing the reply body.

The chain, read out of a memory dump of the retail executable:

- `0x10f1bd0` drives the Konami ID check. It calls `0x12d4160` and then
  switches on `[client+0x220]`: `0` accepts, `1` and `3` each raise an error
  token, anything else retries and then raises one.
- `0x12d4160` is a three-state machine on `[client+0x278]`. State 0 builds the
  request, state 1 polls it, and state 2 reads the transport status from
  `[*client+0x58]`, mapping `0` to "call the body parser", `1` and `2` to
  `+0x220 = 1`, and `3` to `+0x220 = 2`.
- `0x12d3eb0` is the body parser, and it is where this failed.

### The reply format, which is line-oriented

`0x12d3eb0` reads the body with `sscanf(body, "%d")` and branches on that
number alone:

```text
1      accept, after reading three more lines
-102   +0x220 = 3, the credentials were refused
other  +0x220 = 4, retry and then give up
```

On `1` it skips the rest of the status line and copies the next three lines,
dropping `\r`, into three strings on the connection object at `+0x240`, `+0x224`
and `+0x25c`. It accepts only when **all three lengths are non-zero**; an empty
line sends it down the same path as a transport failure, which is exactly what
this server's empty `loginid_password` and `aes_password` did.

Those three offsets are what the accessors at `0x464440`, `0x464400` and
`0x464480` return, and `0x10f1bd0` publishes their values to the rest of the
game under `loginid`, `loginid_password` and `aes_password`, beside a literal
`result=NOERR`. That fixes the line order:

```text
1
<loginid>
<loginid_password>
<aes_password>
```

The body lands in a 512-byte buffer at `[client+4]`, so the three values have to
stay short.

### The mistake this corrects

An earlier note here concluded the reply was form-encoded as
`result=NOERR&loginid=...`. Those four names are real and they are the client's
own, but they were read off the side that *publishes* the parsed values, not
the side that parses them. A name found in a binary says which field it is, not
which wire format carries it. The four names appear nowhere in the parser.

### There is no in-client lever for certificate checking

Worth recording because it rules out a whole family of fixes. PES 2013 imports
WinINet and WinHTTP and **neither `InternetSetOption` nor `WinHttpSetOption`**
(the full import lists are at `0x13f8410` and `0x13f8440`). The client cannot be
made to ignore a certificate by anything it does itself; that has to come from
the prefix's trust store, or from a hook.

## PES 2013 reaches its online menu, and what each step needed

Recorded 2026-09-17, driving a retail client against this server. Every one of
these was a distinct failure with its own screen, and the order is the order
they have to be fixed in.

1. **"Server certificate verification error"** - the `gameid_auth` reply was
   form-encoded and the parser wants lines. See the section above.
2. **"An unexpected problem has occurred while communicating with the PES2013
   server"** - `CMD_SET_CURRENTPLAYER` answered `ERR_REFUSED` with
   `reason="NoSuchSlot"`. This era logs in with `MSG_REQAUTH` and never sends
   `CMD_LOGIN`, so nothing told the World the connection had an account.
3. **`msg="CMD_LOGIN"` in reply to `MSG_REQAUTH`** - the lobby chain renders a
   domain message with the first handler that claims it, and the bridge sits in
   front of the catalog. The bridge now declines `LoggedIn` for the titles whose
   login is the handshake.
4. **`rqid=0` on both login frames** - the bridge looks for a parked
   `CMD_LOGIN`, which this era never sent. The catalog correlates the reply to
   `MSG_REQAUTH`.
5. **Every `CMD_SEND_HEARTBEAT` refused** - the client sends it on the lobby
   socket too, and only the gate knew it.

Two things about the environment, both of which cost a run:

- **The lobby ports have to be reachable at the address the server advertises.**
  The client reads the server list, gets `192.168.0.149:28011`, and the server
  binds that port inside its container. A forwarder on the host is what makes
  the difference between "Establishing communications" forever and a login.
- `$SP/pes13-online-drive.sh` records the button sequence from an error dialog
  to the Friendly Match Lobby, including that the login form comes back with the
  password cleared and that field focused.

Known and not yet fixed: the client is told there is a new Data Pack every time,
and the account does not survive a session, so it asks to create user data
again. Neither blocks the online menu.

## Checking every reply against the client at once

The per-command guards were each written after a retail client rejected that one
reply: one screen, one boot, one fix. Two checks now run against every reply this
server builds, and both found things on their first run.

**Types, from the command schema.** The vocabulary read out of the memory dump
types 211 commands, so every field this server sends can be compared to the
reader the client fetches it with. Four were wrong: `CMD_GET_PLAYERINFO` sent
`area`, `country`, `manner` and `rank` as numbers, and the client reads all four
as text. The same names are numbers in the quick match member record, which is
the point - **the type belongs to the command, not to the name**, and reading it
off another message is what produced these.

**Names, from `.rdata`.** The schema attributes a name to a command by finding
the function that pushes both, and it needs a setter call near the push, so its
attribution has gaps: `green_ping` and `mailcount` are in the executable and in
no command's entry. `tools/pes2013-field-names.py` takes the complete half -
every string in `.rdata` shaped like a field name, with no claim about which
command uses it - and answers only whether the title knows a name at all. That
is what separates an extraction gap from something this project invented.

Twenty-two names fail it, across the menu, the lobby and the account contexts.
They are recorded rather than deleted, because this profile serves PES 2010
through 2013 and only the 2013 executable is in hand: an unknown key leaves the
client's field at its default, where a known key with the wrong type does not.

One caveat the first run made obvious. These handlers serve more than one title,
and checking a command PES 2013 does not have reports every field of it as
invented - `CMD_GET_CHALLENGECODE` and `CMD_GET_PLAYER_DATA` are PES 2021's and
neither name is anywhere in this image. A command whose own name is absent from
the image is skipped.

### Where the eighteen came from, which is the useful part

- **Ten** are PES 2010 field documentation written into `CMD_GET_PLAYERINFO` and
  `CMD_SET_CURRENTPLAYER`: `beginnermark`, `selfreport_level`, `mcount10flg` and
  the rest.
- **`div`** is sharper. PES 2013 has `division`, and the schema puts it on
  `CMD_GET_TOPMENU_INFO`. Neither spelling appears under `CMD_GET_PLAYERINFO`,
  so which one that reply wants is open.
- **The quick match tolerances** show what recorded traffic is worth
  against a retail client. The recorded reply carries six. This client has `tryCount`,
  `ping` and `pingAdd` in its image and `band`, `bandAdd` and `bandTryCount` in
  none of it.
- **The list frames** are the lead worth following. This server sends
  `roomList`, `block_player_list`, `block_player_num` and `list`, all taken from
  a recorded session. The client's own names are **indexed**: `bklist[` and
  `blockplayer_list[` are in its `.rdata`, and note the spelling - `blockplayer`
  against our `block_player`.

- **The entry game watches** - `entryNum`, `gameNum`, `sideinfo`, `video` -
  are the same story again. `video` is in the image only as the URL list's
  `VIDEO`, and the nearest thing to `entryNum` is `entry_count`.

Nothing was changed on the list names or the watches, because the nested array
literal is right for `svrlist` and was verified against a recorded session. Both
forms exist in this protocol, so the spelling has to be read per list rather than
assumed, and the way to settle it is the method that settled the login reply:
find the function that parses it and read which key it builds. That needs a dump
of a running client, which is also what the command schema was read from.

### The pattern, which is worth more than any of the twenty-two

Three separate areas of this server - the quick match tolerances, the list
frames, and the entry game watches - carry field spellings taken from
a recorded session that a retail PES 2013 does not have anywhere in its image.

That is a statement about what recorded traffic is evidence *of*: it establishes the shape of an
exchange - how many frames, in what order, correlated how - and it does not
establish that this title reads those names. `tryCount`, `ping` and `pingAdd`
are in the image beside `band`, `bandAdd` and `bandTryCount` which are not, from
the same six-field reply, which is as clean a demonstration as this will get.

So the corpus rule stands and gains a qualifier: observing traffic beats
reading source, and a retail client's own image beats both for the question
of what a name is called.

## How far the image gets without a dump, and where it stops

`.text` is packed - entropy 8.00, measured, against 5.91 for `.rdata` - so no
parser can be read out of the file. Everything above came from `.rdata`, which
is plain, and it goes further than expected.

**The structural question is partly decidable from literals alone.** A client
reading `bklist=[{...}]` needs the string `bklist`. One reading
`bklist[0].name` needs `bklist[`, because that is the prefix it concatenates an
index onto. So a name that appears only with the bracket cannot be read as a
nested literal. The rule holds against both lists this project settled by other
means: `svrlist` and `ulist` each have a bare literal in the image, and the
nested form was verified correct for both against a recorded session.

By that rule three lists this server sends are wrong: `bklist`, and `entrygame`
on both `CMD_ENTRY_GAME` and `CMD_WATCH_ENTRY_GAME`.

**The exact indexed spelling is recoverable too, for some lists.** The suffix is
its own literal, and seven survive:

    ].date  ].gameplayer_id  ].important  ].info_id
    ].mes_body  ].mes_subject  ].score_

Five of those are `CMD_GET_INFORMATIONLIST`'s field set exactly, so the client
demonstrably builds `ilist[%d].info_id` and the rest. That is the indexed form
proved, from the file, for one command.

**Where it stops.** No `].` suffix matches `bklist`'s own fields - `name`,
`player_num`, `max_player_num` are bare strings in the image. So the bracket says
`bklist` is indexed somewhere and the suffixes do not say how its entries are
spelled, and the client may well accept both forms on different paths. Reading
the parser settles it and nothing else will.

That needs a dump, which is what `tools/dump-packed-image.py` exists for and what
the command schema and the codec field tables were both read from. The pipeline
is: dump a running client, `objdump -D -b binary -m i386 -M intel
--adjust-vma=0x400000` over `.text`, then `tools/pes2013-tables-asm.py`. The
prefix that ran the client is gone, so the next step on this is to stand one back
up and re-dump; every static avenue short of that has now been taken.

## The dump, and the four lists it settled

The prefix was stood back up and the client dumped, which needed one thing the
earlier attempt did not have: the dumper has to be the client's own ancestor.
With Yama `ptrace_scope` at 1, so `/proc/<pid>/mem` is readable only
by a process the target descends from, and a client launched from a shell that
has since exited is nobody's descendant. a local client-run script starts
the game itself and dumps the `pes2013.exe` that appears beneath it, six
processes down.

With `.text` unpacked, `CMD_GET_BLOCKLIST` read directly from its key builder:
it pushes the literal `bklist[`, the loop counter and the literal `].`, then
appends the field name. Indexed, settled, and the opposite of what this project
had been sending since a correction generalised from the server list to a list
nobody had checked.

`tools/pes2013-indexed-keys.py` then reads the rest from the string pools.
MSVC pools a function's literals together and in use order, so the fields a list
is read by sit next to its `<name>[`. Two shapes appear:

    ].info_id / ilist[ / ].mes_subject / ilist[ ...   the suffix is fused
    ]. / bklist[ / name / block_id / max_player_num   the suffix stands alone

The output is `corpus/pes2013/reference/indexed-keys.txt`, forty-one list
literals with their pools. Four results changed code:

- **`ilist`** is indexed, with five fields: `info_id`, `mes_subject`,
  `mes_body`, `important`, `date`. A sixth, `present`, is nowhere in the image.
- **`entrygame`** is indexed, and the only fused suffix beside it is
  `].gameNum`. `entryNum` does not appear in the dump at all - it was the slot
  index, which an indexed key already carries.
- **`md5`** does not appear in the dump either, so the URL list's digest was
  going nowhere.
- **`block_id`** sits in the block list's pool and this server does not send it.

### A recorded session disagrees, and the client wins

A recorded session carries `ilist=[{...}]` and an `md5`, and real clients
played through it. Both statements are true at once, because an unread list and an empty
list render identically and a field nobody reads costs nothing to send. This is
the sharpest available demonstration that recorded traffic is
evidence of what a client *tolerates*, never of what it *reads*.

The wire-reply-scoring test that excludes client-read commands via `READ_FROM_THE_CLIENT` now excludes those three commands
from its agreement score by name, and holds them to the client instead. The
floor moved down, from 33 to 31, for the first time - which is correct, because
agreeing with the recorded session on those three is now a failure.

### What the extractor cannot say

Adding the gate handler to `tests/pes2013_schema.rs` produced seven type
contradictions at once, all of them false. The gate parses several commands in
one function, and the schema extractor attributes by proximity, so
`CMD_GET_SVRVERSION` and `CMD_GET_URLLIST` come out with identical `reads:`
blocks and both claim to read `svrlist`. Half the commands that have a `reads:`
set share it with another command. A set that describes several commands
describes none of them, and the test drops them rather than assert a type
nothing established.

### The list frames, which were three invented names

`tests/pes2013_schema.rs` had been carrying `block_player_list`,
`block_player_num` and `list` on its exception list, all three from a recorded
session and none of them anywhere in the client's image. The pools name their
replacements:

    blockplayer_list[   blockplayer_list_num  pid  name  skill_level
                        nickname_id  room_id  rating
    roomplayer_list[    roomplayer_list_num  pid  ntl_nat_type  host_addr
                        reflexive_addr

`roomplayer_list`'s pool is a room member and its addresses exactly, which is
what `MSG_REQRMEMBERLIST` answers. Both lists now use those names, and
`ListFrames` carries an `indexed` flag because the third list in the same table
is not settled.

`blockplayer_list` is bracket-only, so indexed is read rather than inferred.
`roomplayer_list` has one bare literal against two bracketed, like `svrlist`
does, so its shape is inferred and the client may read it both ways on different
paths.

`MSG_ROOMLIST`'s `roomList` is the one name still taken from the recorded session alone.
It is not in the image either, so the client does not read it under that name,
and nothing in the image is close enough to swap in - `lobby_list[` is the
nearest and carries a block's fields, not a room's. Replacing a known-wrong name
with an unknown-wrong one buys nothing. That one needs the parser.

## The codec, which is the whole protocol in one place

Nothing in this client is parsed by hand-written per-command code. There is one
read codec at `0xce5bc0` and one write codec at `0xce58e0`, and every command
hands its codec a descriptor array built on its own stack. That is why a search
for per-command parsers finds so little: there are only 493 calls to the typed
readers in the entire image, and 128 calls to the two codecs.

The read codec walks 16-byte entries and the write codec 20-byte ones:

    [0] char*  field name, NULL terminates the array
    [1] u32    type code, switched on to pick a reader
    [2] void*  destination
    [3] u32    destination size, checked against the type's minimum

The read type codes are the codec's own switch arms, each calling one typed
reader, and every reader writes `0x7b` when the field is absent or malformed:

    0 int8    1 uint8    2 int16   3 uint16  4 int32
    5 uint32  6 int64    7 float   8 string  9 bool

This settles the question the string pools could only approximate. `svrport` is
`uint16` and `svrgid` is `uint16`, not the 32-bit numbers this project sends;
`xuid` is `int64`. Those are widths, read off the parser, not inferred from a
sample value.

`tools/pes2013-codec-tables.py` recovers the arrays from decompiled code, and
`corpus/pes2013/reference/codec-tables.txt` is the result: 75 descriptor arrays
and 400 typed fields.

### Why a decompiler was necessary

`tools/pes2013-tables-asm.py` reads the same tables from a disassembly and gets
17 commands out of 197. The entries are built slot by slot on the stack and a
slot is often filled from a register computed earlier, which is constant
propagation - what a decompiler does and what a regex over `objdump` cannot.
Ghidra names each slot for its stack offset, so the array is recoverable by
sorting offsets and reading four at a time.

Two things had to be right first. The codec is `__thiscall` and takes the array
in ECX, which the decompiler does not recover, so there is no call argument to
start from and the runs have to be found in the frame instead, validated by the
type code and the size agreeing. And function bounds cannot come from a seed
list, which is a deliberate superset: bisecting it splits real functions, and
Ghidra's own bodies under `-noanalysis` are worse, the largest spanning 14 MB
and mentioning every command in the image. Call targets for starts and `int3`
padding for ends gives a median function of 1762 bytes, which is a function.

### What is still open: which command owns which table

The command is not statically recoverable. There is no (command name, handler)
pair anywhere in the client's data, no handler address is ever pushed beside a
command literal, and walking four levels of direct callers from a table reaches
a command name for 8 tables out of 128. The reply handler is called through a
function pointer, so the binding is made at runtime.

Labelling by field-set overlap against captured traffic was tried and rejected.
It labels a two-field table `{ball_type, substitution}` as `MSG_REQROOMLIST`,
because a small field set overlaps almost anything. Shipping that would put
guesses in the corpus under the name of the client.

So the tables are keyed by the address of the function that builds them. The
fields and their types are the part that was being guessed, and they are now
read; which command carries them is settled per table, and the run-time binding
is visible to a debugger even though it is not visible to a disassembler.

### Fields the client reads that this server has never sent

`xuid` (int64), `mpid` and `guest_mpid` appear in four or five tables each and
in none of this server's replies.

## The tracer works, and the first thing it corrected was the type table

Breaking on the read codec in a live client logs the descriptor array it is
handed. The first run that produced anything gave four tables, all from the gate
sequence: the server list entry (`svrtype`, `svrport`, `svraddr`,
`max_player_num`, `player_num`, `svrgid`), the four version strings, the URL
list's `type` and `url`, and an NTL-side variant carrying `userCount`, a name
this project has never sent.

It also disproved part of the static reading. Every text field arrived under
type code 9, which the static pass had labelled `bool`. `FUN_00ce5b10` settles
it: it allocates a buffer, reads the token, unquotes it and calls
`std::string::assign`. Codes 8 and 9 are both text and differ only in where the
value lands - 8 into a fixed buffer, 9 into a `std::string`. There is no boolean
type in this codec, and `corpus/pes2013/reference/codec-tables.txt` had five
fields typed wrongly because of it.

### Two harness faults that cost four client runs

Neither was in the tracer.

**The gate conversation is over before the title screen appears.** The runner
waited for the title screen and then attached, and a capture timestamps the gate
exchange 38 seconds before the tracer armed. Every codec call had already
happened, so the log came out empty and looked like the breakpoints were wrong.
The runner now attaches as soon as the process exists and drives from a child.

**The gate's ports were not reachable.** `pes-gate` runs on `pesnet` publishing
only port 5000, while the DNS hook and `advertise_ip` both point the client at
the host's LAN address. The path that closes that gap is `pes-proxy`, listening
on the host and forwarding to the container, which records the traffic as a side
effect. Publishing the container's ports works too, and conflicts with the
proxy; the proxy is the project's own route and is what the capture corpus comes
from.

### What the tracer still does not give

The command name. `msg="CMD_X"` is in the reply text, but ECX at the codec is
not the parser object - it is a stack address beside the array - so the field
comes out `?`. The tables are distinguishable by their fields and by the caller
address, and the proxy capture taken alongside carries the real frames, so
correlating the two is the way to label them. That is not done yet.

## Naming a table, by joining the trace to the traffic

The tracer cannot read the command, so the command comes from the wire instead.
`revoserver-proxy --raw` records the frames while the tracer records the tables, and
`tools/pes2013-label-trace.py` decrypts the capture and names each table by the
reply whose field names contain all of it.

Three of the four tables the gate sequence produces name themselves that way:

    CMD_GET_SVRLIST     svrtype svrport svraddr max_player_num player_num svrgid
    CMD_GET_SVRVERSION  version patch_version dlc_version eula_version
    CMD_GET_URLLIST     type url

The fourth, `svrtype svraddr svrport userCount`, matches nothing captured, which
is the right answer: it is on the NTL side and `userCount` is a field this server
has never sent.

This is the same shape as the field-overlap scoring that was tried against
recorded traffic and rejected, and the difference is what makes it
sound. These replies are what this client was reading at that moment rather than
what a recorded session once carried, and the tables are large and exact rather than
two generic fields that overlap anything. A table matching several commands, or
none, is left unnamed.

### What the capture confirmed along the way

`annnounce_info_list_num` is spelled with three `n`s in the client's own image,
beside `announce_info_list` with two. This server sends both exactly as the
client has them. It reads like a bug in our reply and is not one.

The gate sequence in full, from a decoded capture: `CMD_GET_SVRLIST`,
`CMD_GET_SVRVERSION`, `CMD_GET_SVRTIME`, `CMD_GET_URLLIST`,
`CMD_GET_TOPINFOLIST`.

### Why the trace stops at the gate

The traced run never went online. A screenshot taken after the drive finished
shows the client in an exhibition match, PAN v SEN, four minutes in: the blind
button presses walked it out of the title screen and into a local game.

So the gate traffic in the capture is not a login attempt failing. It is the
client's own background polling, five identical runs of `CMD_GET_SVRLIST`,
`CMD_GET_SVRVERSION`, `CMD_GET_SVRTIME`, `CMD_GET_URLLIST`,
`CMD_GET_TOPINFOLIST`, every one answered `NOERR`, while the player was in a
match. Nothing reached 28011 or 28012 because nothing asked to.

a local client-run script says in its own header that it starts from an
error dialog or the online mode carousel. What is missing is the leg before it,
from the title screen to the online menu, and that cannot be written by guessing -
guessing is what produced the exhibition match. Its own header says how it
was made: every step read off a screenshot. The same is needed here, once, and
then it is a script.

Until then the tracer covers the gate and nothing past it, and the gate is the
part that is now completely read: three of its four tables named, with types,
from the client itself.

## How the client picks a parser: a vtable and a state machine

Unmapping the dump and letting Ghidra's PE loader analyse it gives 47,321
functions with a median size of 113 bytes and two over 64 KB, against a seeded
run whose largest "function" spanned 14 MB. With those bounds the dispatch
decompiles, and it answers the question that three earlier attempts got wrong.

`FUN_0057c020` is a state machine, five states on a byte at `this+0x136`, and
the two states that matter make **virtual** calls:

    case 1: (**(code **)(*param_2 + 0x10))();
    case 2: (**(code **)(*param_2 + 0x14))();

So a command is an object. Building its request and parsing its reply are
virtual methods at fixed vtable slots, and the state machine drives one command
object through send and receive. That is the binding, and it is in the image as
a vtable, exactly where a cross-reference scan for `push imm32` would never look.

It also explains every earlier dead end. The table-building functions are not
the virtual methods - only 9 of the 102 functions containing a codec call
appear as a pointer anywhere - they are called *by* them, several frames down.
A caller walk from the table therefore has to climb past those frames before it
reaches anything a vtable names, which is why three levels found 8 names out of
128 and correct bounds alone did not improve it.

### What was wrong before, in order

1. "The binding is not in the binary." It is: a vtable.
2. "It is bound per request through a function pointer." Half right, and useless
   as stated - it is a virtual method, which is a function pointer in a
   structure that can be found statically.
3. "Correct function bounds will let the caller walk name the tables." They did
   not, on their own. The walk has to climb to a vtable-resident function, not
   to a command literal.

## The requests, read from the state machines that send them

Each service drives its commands through one function shaped as a state machine.
A state builds a request and names it; the state it hands over to parses the
reply. Both halves sit in the same function, in order:

    case 5:  FUN_00589780("timeout", ...)      set a number field
             FUN_00589740("svrtype", ..., 1)   set a text field
             FUN_005896f0("CMD_GET_SVRLIST")   name the command
             FUN_0057cd70(6)                   hand over to state 6
    case 6:  ... FUN_00551130(...)             the reply's field table

`FUN_005896f0` is called with a literal command name from 193 functions, and
`tools/pes2013-state-machines.py` reads them: **175 of the 197 commands, 151 of
them with their request fields and types**, in
`corpus/pes2013/reference/command-requests.txt`.

This is the third approach to naming a table and the first that works on the
image alone. Attributing by proximity gave 38 of 75 commands one shared field
set. Walking callers reached a name for 8 of 128, and still only 12 once the
bounds were correct, because the table builder sits several frames below
anything that knows the command. The state machine knows it, because it is the
thing that sends the request.

Two things had to be right first, and both were wrong for most of a session.
The dump has to be unmapped into a real PE, or these functions do not decompile
at all. And the split has to be on the naming call rather than on `case` labels:
only 25 of the 193 render as a `switch` and the rest come out as if/else chains,
which silently cost 133 of the 175 commands on the first attempt.

## Pairing a reply table to its command: what works and what does not

The request side is solved and the reply side is not, and the reason is
structural rather than a missing trick.

A service machine names a command and hands over to the state that parses its
reply, so reading the two in address order pairs them. Which of the two
surrounding `name` calls owns a table is decided by the codec it uses: a table
calling the read codec parses the reply of the command named **before** it, one
calling the write codec builds the request of the command named **after** it.
Without that distinction the rule mis-assigns, and `0x551130` is the example -
it sits after `CMD_DISCONNECT` and belongs to `CMD_REG_SVRLIST`.

`tools/pes2013-pair-tables.py` does this at instruction level, because the same
edge is rendered four ways in decompiled C - a literal argument, a variable, a
`goto` label, a shared tail - and regex over those found 2 pairs out of 197,
while a `call` and the `push` before it are unambiguous.

It pairs **6 commands**. The limit is not the rule:

- 124 functions call a table builder. Only **7** of them reference any command
  literal at all.
- Of 193 machines that name a command, only 8 call a table builder directly.
- 1,778 vtables have 8 or more slots. **None** has exactly one command and a
  table, because a service class handles many commands.

So the reply parser genuinely does not know which command it is parsing. The
command lives on the object, put there by the send side, and the only static
link is the state edge inside a machine that both sends and parses. The gate is
one of those, which is why its three tables came out and most do not.

An earlier note in this file said the vtable walk "closed the chain" from table
to command. It did not. It closed the chain from a table to the **class** that
owns it, which is a service handling many commands, and that is a weaker result
than it was written up as.

## Three shapes, traced end to end

Bulk matching kept returning single digits, so three commands were traced by
hand instead. They are not all the same shape, which is why one rule never
covered them.

**A service state machine.** `CMD_GET_SVRVERSION` and the rest of the gate live
in `0x590850`, one function for the whole service, dispatching on a state at
object offset `0x18` through `jmp [reg*4 + 0x590f80]`. Each send state ends
`call 0x5896f0` (the command name, from the literal pushed before it) then
`push <state>`, `call 0x57cd70`. The state it hands over to parses the reply. So
send and parse are in one function and the pairing is exact. 23 machines are
shaped this way.

**A per-command function.** `CMD_GET_PLAYERINFO` is `0x5a9a60`, which is the same
idea for one command and rendered as if/else rather than a switch:

    state = *(this + 0x18);
    if (state == 2) { get the payload; FUN_005a8970(payload); state = done; }
    else if (state == 0) { build the request; name it; hand over }

That function is slot 4 of its own five-slot vtable, which is the command's
class. Send and parse are again in one function, so this is exact too.

**A shared record parser.** `0x550150` reads `p2ptimeout`, `green_ping`,
`green_band`, `green_delay`, `green_loss`, the `red_` and `yellow_` versions,
`mailcount`, `newmail`, `invite_num`, `delay_frame_2players`, `camera_probi`,
`check_game_ping_max`, `proto_opt`. That is the settings blob, which this
project already answers under `CMD_SET_CURRENTPLAYER`. It belongs to no command:
it parses a record, and it is called on whatever object holds one.

### What that means for the remaining tables

64 of the 85 reply parsers have no command-naming ancestor, and the third shape
says why: many of them are not per-command parsers at all. Asking which command
owns them is the wrong question. They are record types, and the right question is
which commands carry that record - which the field names answer directly, since
a settings blob or a server-list entry is recognisable on sight.

So the count to quote is not "13 of 197 paired". It is: every command's request
is read, every reply table's fields and types are read, and what is missing is
the join between them for the tables that are per-command rather than per-record.

### A detection bug worth recording

The vtable walk required each slot to be a function entry Ghidra had named.
Several real slots are not - `0x716080` is one - so runs were cut to a single
entry and a 40-slot vtable read as "1 slot". Use the `.text` range, not the
function list.

### The catalogue, and what it says we are missing

`corpus/pes2013/reference/reply-parsers.txt` splits the 85 reply parsers the two
ways the client actually has them:

- **11 per-command parsers**, sitting in the same function that sends the
  command, so the pairing is read straight off the code.
- **74 record parsers**, 40 of them with a recovered field set. These belong to
  no command. `0x550150` is the settings blob, `0x551660` a room
  (`room_id`, `gamer_num`, `max_players`), `0x555720` a block player
  (`pid`, `nickname_id`, `rating`, `room_id`, `xuid`), `0x54e6c0` a match roster
  entry (`pid`, `mpid`, `guest_mpid`, `enter_no`, `game_no`, `xuid`, `rating`),
  `0x5b3fc0` a competition (`compe_id`, `compe_fee`, the entry and match
  windows, the team-power limits).

Those parsers read **128 distinct field names**, and **76 of them appear nowhere
in this server's key-value code**. Not all are gaps worth filling - some belong
to modes this project does not serve - but each one is a field a retail client
reads and this server has never sent, which is the failure mode this whole era
cannot diagnose from the outside. The full list is in the catalogue; the ones
that touch what is already implemented include `mpid`, `guest_mpid`, `xuid`,
`ping_add`, `player_list_num`, `player_capacity`, `score_1st` through
`score_ex2nd`, `now_yellow_card_count` and `now_red_card_count`.

## The table extraction was wrong twice, and both are fixed

Re-running the extraction against the properly analysed image, rather than the
seeded one, turned up two faults in the extractor that had been quietly costing
most of the data.

**It only accepted a pointer as a field name.** With seeded bounds the
decompiler prints `uStack_30 = 0x140c470`, an address; analysed properly it
prints `local_100 = "fairplay_num"`, the string itself. The extractor took the
first form only, so a correct decompile produced **zero** tables and the earlier
numbers all came from the worse input.

**It demanded a buffer size for text fields.** Type 9 reads into a `std::string`
that the codec allocates, so the entry carries no size and the codec's own
switch arm has no size guard. Requiring one truncated every table at its first
text field - which is why `CMD_GET_PLAYERINFO` came out as `fairplay_num` alone
instead of `fairplay_num`, `manner`, `disconnect_rate`.

The corrected corpus is **93 descriptor arrays and 564 typed fields**, against 75
and 400 before, and the field lists are no longer cut short. They name **268
distinct reply fields**, of which **162 appear nowhere in this server's
key-value code**.

### The join is still the gap, and the number is small

Every route tried against the corrected tables - the state machine's jump
table, the codec direction, the payload fetch, the nearest command-naming
ancestor - pairs between 3 and 13 commands. The reason has not changed: a
reply parser is handed a payload and a table, and nothing in it names the
command. Where the send and the parse share a function the pairing is exact and
that is the handful; everywhere else the tables are record parsers shared
between commands, and the question does not have a single answer.

## Tracing the indirect call, and the vtable bug behind three failed attempts

The parse is reached through `call dword ptr [reg+0x14]` - an indirect call
whose target depends on which object is in the register. Saying it "cannot be
followed" was wrong; it had not been followed. Following it needs the object's
class, which means the vtable, which means knowing where each vtable begins.

**And that is where three earlier attempts went wrong.** MSVC lays vtables next
to each other in `.rdata` with no padding, so splitting them by contiguity joins
them. One such blob came out as a single 104-slot vtable holding the same method
at index 40 and at index 92, because it was several classes read as one. Every
attempt to look at "slot 4 of the class" was reading into a neighbour, which is
why `slot 4 names it, slot 5 parses it` returned one result and then zero.

A vtable's real start is the address a constructor stores into an object, so the
starts are the immediates in code that point at a run of code pointers:

    mov dword ptr [reg], offset vtable      c7 /0 imm32
    mov reg, offset vtable                  b8+r imm32
    push offset vtable                      68 imm32

`tools/pes2013-vtable-starts.py` recovers **3,954** of them, median 14 slots,
against the contiguity method's handful of giant blobs.

With real boundaries, 97 vtables name exactly one command, and 11 of those reach
a field table from one of their slots. That is `corpus/pes2013/reference/
command-replies.txt`, and the tables it recovers are substantial rather than
token: 44 fields for `CMD_DOWNLOAD_AD`, 21 for `CMD_GET_COMPLG_LIST`, 13 for
`CMD_GET_COMPLG_PRE_RESULTS`, 11 for `CMD_ENTRY_GAME`.

It is 11 and not 197. The remaining classes either name no command in any slot
or reach no table by direct calls, and each of those is another indirect edge of
the same kind. The method is now right; what is left is applying it to the edges
that are still unresolved.

### Devirtualising the self-calls

A method mostly calls its siblings on the same object: `call dword ptr [this+K]`,
which resolves to slot `K/4` of the class's own vtable. That needs no analysis
beyond knowing the class, which the corrected vtable starts now give, and it is
safe to over-approximate here because only classes naming exactly one command are
considered - anything reached is still that command's.

Following those edges as well as the direct ones enriches the tables it can
already see: `CMD_GET_COMPLG_TOURNAMENT` goes from 4 fields to 18,
`CMD_DOWNLOAD_AD` from 44 to 47, `CMD_GET_COMMU_CARD` from 2 to 6.

`corpus/pes2013/reference/command-replies.txt` is the union: **11 commands, 135
reply fields with types**. The commands missing from it are ones whose class
could not be pinned to a single command, or whose parser is reached by an
indirect call on a different object than `this` - that second kind needs the
object's origin traced, which is the next edge and the same technique again.

### Tracing member objects, which did not help

The last kind of indirect call is on an object the class owns rather than on
`this`. A constructor installs its members' vtables as well as its own, so the
classes a constructor mentions are the classes its members are, and their slots
are reachable from it.

Following that adds nothing: 8 commands and 101 fields, all already in the
union. The edges that remain unresolved are not member calls.

### Where the static work stands

`corpus/pes2013/reference/command-replies.txt` holds **11 commands and 135 reply
fields**, resolved three ways that agree with each other. Every technique tried
after that returns a subset.

The commands still missing fall into two groups, and neither is another variant
of the same search:

- **Classes naming more than one command.** The class is known and its tables are
  known; which of its commands owns which table needs the state edge inside it,
  which is the gate's shape and readable one service at a time.
- **Parsers reached by an indirect call on an object that is neither `this` nor a
  member.** Resolving those needs the object's origin traced through whatever
  passed it in, which is interprocedural and not a pattern match.

The tables themselves are not the gap. 93 structs and 564 typed fields are
extracted and correct, and 162 of the field names they contain are ones this
server has never sent.

## Coverage, in percentages

Historical: superseded by docs/pes2013-protocol-shapes.md and docs/titles.md.

Against the 197 commands in `crates/pes-era-keyvalue/src/catalog.rs`:

| | count | of 197 |
|---|---|---|
| named from the client | 174 | **88.3%** |
| with request fields and types | 62 | **31.5%** |
| with reply fields resolved | 11 | **5.6%** |

And the reply side as structs rather than per command:

| | count | |
|---|---|---|
| structs extracted | 93 | |
| typed fields in them | 564 | |
| distinct reply field names | 268 | |
| already sent by this server | 106 | **39.6%** |
| never sent | 162 | **60.4%** |

A correction to earlier notes in this file: the request-side figure was quoted as
151 commands. 151 is the number of field lines; it is **62 commands**. The
mistake was counting `sends` lines rather than the commands above them.

So the honest summary is that the command vocabulary is nearly complete, a third
of the requests are described field by field, the reply structs are extracted in
full, and joining those structs to commands is at 5.6% and is the work that
remains.

## The blocker after registration: three packet ids that are not the envelope

Historical: superseded by docs/pes2013-protocol-shapes.md and docs/titles.md.

**Observed**, 2026-09-17, driving a retail PES 2013 against this server.

With `CMD_GET_SERVER_ENV`, `CMD_SET_PLAYERPROFILE` on the menu context, and the
rest of the commands this generation's own tables settle, the client now
completes the whole registration sequence: gate, login, user data, avatar,
nickname, profile. It then shows **"Unable to connect."**

That dialog is not what it sounds like. Three things rule out the obvious
readings:

- **No refusal.** Not one `ERR_*` reply in the entire session. Every command the
  client sent was answered `NOERR`.
- **No failed connection.** `tools/dnshook` logs every `connect()` the client
  makes. The last two are 28011 and 28012, both of which answered. Nothing was
  dialled and refused.
- **The last key-value exchange completes.** `CMD_GET_PLAYERINFO` is asked and
  answered with its full 45-field reply, 1208 bytes on the wire.

What the server log says instead:

    packet not served  packet=0x0070 name="UNKNOWN" body_len=1024 answered=false gap=NoHandler
    packet not served  packet=0x0071 name="UNKNOWN" body_len=1024 answered=false gap=NoHandler
    packet not served  packet=0x0072 name="UNKNOWN" body_len=264  answered=false gap=NoHandler

This era's key-value envelope is packet id **`0x0060`**, in both directions, and
every command in this document travels on it. These three do not. They arrive
around `CMD_SET_AVATAR` - which the capture shows the client sending once, with
`avatar_data_size=12288`, and which is the one request in the session with no
reply of any kind.

**Read, and it is not a second framing.** The outer frame is identical in every
respect - same 8-byte header, same MD5, same Blowfish-ECB under the same key,
same continuous XOR, and the packet counter continues from the key-value
conversation on the same connection. Only the id and the inner header differ.
These are one message too large for a frame, split across twenty-five of them:

    0x0070  first         u32 total, u32 this, u32 total, u8 flag, then `this` bytes
    0x0071  continuation  u32 this, then `this` bytes
    0x0072  last          u32 this, then `this` bytes

The last nine bytes of the first frame's header are the ordinary inner header
every `0x0060` frame carries - `this`, `total`, `flag` - which is why a
single-frame message shows the same number twice: there the slice *is* the whole
message. The `u32` in front is the transfer's own total.

Verified against the capture: 1011 + 23x1020 + 256 = 24,727, exactly the
declared total, and the reassembled text's own `avatar_md5` matches an MD5 taken
over the 12,288 bytes its `avatar_data` decodes to. So the parse is right, not
merely plausible.

The client waits for an acknowledgement on the ordinary envelope, and a server
that does not know these ids sends none - there is no command name in a chunk
to refuse - so it times out and reports it as a connection failure.

Implemented in `crate::envelope::Chunk` and
`ContextService::absorb_chunk`; the reply goes back on `0x0060` like any other,
because the client matches on `rqid`.

### How it was read

Not from the client's code, and it did not need to be. `revoserver-proxy --raw` records
bytes rather than frames, so the capture already held them; what was missing was
a reader that walks a *stream* rather than a capture record. The XOR key cycles
over the whole connection, so a record is only decodable at its own offset -
reassembling per (connection, direction) first is what makes a frame walk
possible, and the walk is what showed ids other than `0x0060` at all. That is
`tools/pes13-frames.py`.

The first reading of the server log - three unknown packets of 1024, 1024 and
264 bytes - was three *kinds* of frame, not three frames. There are
twenty-five, and the log deduplicates by id.

## What the server is not doing wrong

**Observed**, with `PES_DISCOVERY=1` and a freshly dropped database.

The client completes gate, login, player creation, avatar upload, nickname and
profile, then shows "Unable to connect." and sends nothing further - no retry,
no second connection, no timeout-and-repeat. The dialog is the client's own
generic failure, not a transport error.

Everything that could be a server fault has been ruled out by measurement rather
than by argument:

- **Nothing is refused.** Not one `ERR_*` in the session.
- **Nothing is unparsed.** Discovery mode acknowledges every unmapped mutation
  and logs it; the log is empty. No `packet not served` either, so every frame
  reached a handler.
- **Nothing is misdialled.** `tools/dnshook` logs every `connect()`. The client
  only ever reaches 15010, 28011, 28012, 5001 and 80, all of which answer, and
  its last connection is the menu socket it is still holding.
- **The last reply is correct and complete.** `CMD_GET_PLAYERINFO` echoes its
  `rqid`, carries every field the client's own parser reads - checked against
  `FUN_005a8970`, not against the schema - and its `list_num` is the count the
  parser guards `compe_list[` with, so zero correctly skips that loop.

So the client parses a good reply and then decides, on its own, not to continue.
Whatever it is waiting for is not something it has asked this server for.

That narrows the next step to one question, and it is a reading question rather
than a driving one: **what does the code that owns the `CMD_GET_PLAYERINFO`
request object do when that object reaches its terminal state?** The state
machine at `0x5a9a60` sets `this+0x18` to `0x1869e` and stops; something polls
for that and branches. The branch is the answer.

The object is constructed by `FUN_005a88a0`, which fourteen functions call -
found with `tools/ghidra/Xrefs.java`, since a `call rel32` is invisible to the
byte scan. None of the fourteen carries a string literal, so they are factories
rather than the sequence driver, and the driver is another level up.

## The screen that owns the post-registration commands

Found by intersecting callers rather than climbing: the constructors for
`CMD_GET_PLAYERINFO` and `CMD_GET_NORMALEND_RATE` have exactly one caller in
common, `FUN_005e9360`. That is not a sequence driver but a **constructor for a
composite object** which embeds nine command sub-objects, and its vtable is
`0x1424e60`.

Reading slot 4 of each sub-object's vtable gives the machine, and the machine
gives the name:

| constructor | machine | command |
|---|---|---|
| `0x631480` | `0x631610` | `CMD_GET_PLAYERLIST` |
| `0x628bb0` | `0x6290f0` | `CMD_DISCONNECT` |
| `0x62a900` | `0x62ac50` | `CMD_GET_QUICKMATCHOPTION` |
| `0x62a7d0` | `0x62af10` | `CMD_SET_QUICKMATCHOPTION` |
| `0x631900` | `0x6319d0` | `CMD_GET_NORMALEND_RATE` |
| `0x631b00` | `0x631c60` | `CMD_SET_AVATAR` |
| `0x631f90` | `0x632050` | `CMD_GET_SERVER_ENV` |
| `0x632270` | `0x6325a0` | `CMD_SET_PLAYERPROFILE` |
| `0x5a88a0` | `0x5a9a60` | `CMD_GET_PLAYERINFO` |

Eight of the nine are commands a driven client has been seen sending. The ninth,
`CMD_SET_QUICKMATCHOPTION`, it owns and has never sent.

### Two things this settles

**`CMD_SET_PLAYERPROFILE`'s machine is `0x6325a0`, and that address is not in
`command-requests.txt`.** The extraction missed it. So the completeness guard
that reads that file - `every_command_the_pes2013_client_can_send_is_in_the_catalog` -
is checking against a list that is itself short, and a machine absent from it
is invisible to the check rather than caught by it. How many others are missing
is not established.

**The `error_*` fields carry a token, not a flag.** `0x6325a0` reads a field and
`strcmp`s it against `"ERR_NGWORDININTRO"`, acting only on a match. This server
sends `error_intro="0"`, which is not that token, so the client reads it as
success - correct by luck rather than by design. The honest value is the empty
string, and the field's vocabulary is a set of `ERR_*` names rather than `0`/`1`.

Neither is the blocker. The client still parses a complete `CMD_GET_PLAYERINFO`
and stops without asking for anything else.

## The complete protocol surface

`docs/pes2013-protocol-shapes.md` is the enumeration this file's earlier
sections kept approaching one mechanism at a time: all 833 functions that touch
the wire, classified, with nothing unexplained. Read it before adding anything
here about how a command is routed. It corrects two claims made in this repo -
that a jump table dispatches replies, and that most reply parsers cannot be
attributed statically.
