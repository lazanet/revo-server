# pes-dnshook

A client-side hook that points a game at a chosen server without touching the
system hosts file, the machine's trusted certificates, or its registry. It loads
as a proxy DLL from the game directory and reads `pes-dnshook.toml` beside it:
one `[[server]]` entry per server the game talks to, saying everything about it
in one place.

```toml
[[server]]
hosts = ["pes13-pc-gate.winning-eleven.net", "ntl.konamionline.com"]
to = "203.0.113.7"          # an IPv4 address, a hostname, "system", or "block"
tls = "strip"               # "check" (default), "skip-verify", or "strip"
ports = { 15010 = 25010, 5001 = 25001 }   # dialled = reached, toward this server only
exe = ["pes2013.exe"]       # optional: this entry only applies to these processes
```

Nothing in the file format is specific to one game. `pes-dnshook.toml` in this
directory documents every key.

Phase J of `docs/coverage.md`.

## Why not the hosts file

The hosts file works and needs no code, which is why the capture instructions
in `docs/pes2021-gate-sequence.md` use it. It also needs administrator
rights, changes name resolution for the whole machine rather than one game, and
is easy to leave behind after a session. This is per-process and per-title, and
its policy is a file the operator ships with a server.

## Which name to install it under

The DLL exports the full surface of every proxy target it supports, so the same
built file works under any of these names. Copy it into the game directory as:

| Name | Exports | Supported |
|---|---|---|
| `dinput8.dll` | 5, all forwarded | **Yes.** The only complete one. |
| `winmm.dll` | 186, of which 4 are forwarded | No. |

**The rule that decides this: a proxy must export everything the real library
exports, not merely what the executable imports.** An export left out does not
fail at load. The loader binds each unresolved import to a stub, and the
process aborts the moment anything calls one - which reaches a player as a game
that closes at startup with no error and no fault address. PES 2021 does
exactly this with `winmm.dll.mmioStringToFOURCCA` (observed, in the client log),
even though `PES2021.exe` itself imports only the four timer functions.

`dinput8.dll` is supported because its whole surface is five entry points, all
of them forwarded here. `winmm.dll` would need 186 and is not usable until they
are generated; `build-in-docker.sh` compares the built export table against the
real library's and fails the build rather than letting a gap reach a game
again.

Names deliberately not supported: `dxgi.dll` and `d3d11.dll` are both imported
by PES 2021, and both commonly taken by
ReShade. `dsound.dll` and `xinput1_3.dll` are imported by ordinal only
(observed, in both titles' import tables), which makes a forwarder that much
more fragile for no gain. `version.dll` is the usual first choice for this
pattern and is **not** imported by either PES executable, so a proxy under that
name would never be loaded at all.

### Sitting behind another proxy DLL

If something else already occupies the name, rename the existing file to
`<name>.orig.dll` and install this one in its place. The forwarders look for
`<name>.orig.dll` beside themselves before the system directory, so both run
and the chain is preserved. `Sider`, the usual PES modding tool, injects from
its own executable rather than claiming a library name, so it does not collide
in the first place.

## What it hooks

`getaddrinfo`, `GetAddrInfoW` and `gethostbyname`, in the import table of every
loaded module.

Both PES2017.exe and PES2021.exe import `getaddrinfo` from `ws2_32.dll` and no
other name-resolution entry point (observed, from their PE import tables), so
that one function covers the game's own lookups. The other two are there for
`winhttp.dll` and `wininet.dll`, which both titles import and which resolve
names from inside themselves, and for the older titles in this project that
predate `getaddrinfo`.

A redirect rewrites the requested name and calls the real function rather than
building a result structure. The caller frees the result with `freeaddrinfo`,
which only understands memory `ws2_32` allocated itself.

This is also what makes a hostname target work: the substituted name is looked
up by the real resolver on the spot, so an entry can point at a dynamic DNS name
and the game follows a server that moves without being restarted. There is no
recursion, because the hook calls `ws2_32` directly rather than through the
table it patched.

Patching runs on a background thread and repeats, because this DLL loads while
the process is still resolving its own static imports and later modules would
otherwise be missed.

## Moving the clock, for a title that retired itself

`pretend_date` in the config makes the game read a different wall-clock date.
Empty, the default, leaves the clock alone.

It exists because a client can refuse to go online without asking anyone. PES
2017 shows "The network service for this title was terminated on 05/17/2018
4:00 (UTC)" and returns, having resolved no gate and opened no socket. Nothing
a server sends can reach a decision made before the client speaks, so the
decision has to be reached inside the client - the same place, and the same
mechanism, as the name resolution this DLL already changes.

**Whether PES 2017's refusal is a clock comparison is not established.** The
sunset date is not a constant anywhere in `PES2017.exe`, but neither is the
message, and both would live in the executable's encrypted `.sdata`, so its
absence proves nothing. This setting is how to find out.

What it does: computes one offset at load, the difference between the
configured date and the real clock, and adds it to `GetSystemTime`,
`GetLocalTime` and `GetSystemTimeAsFileTime`. An offset rather than a frozen
value, so time still advances - a stopped clock breaks timeouts and animation
and looks like a hang. `GetTickCount` and the performance counter are left
alone deliberately: they measure intervals since boot rather than the date, and
shifting them would break what the offset was chosen to protect.

    pretend_date = "2018-05-01"

The date maths is hand-rolled to keep the DLL dependency-free, so it is tested
on the build host rather than only in the game: see the tests in `src/clock.rs`.

## Accepting a server's certificate

`tls = "skip-verify"` on an entry makes the game accept that server's TLS
certificate without checking it. Every other server is checked as normal.

The treatment applies to requests that name the server by any of its `hosts`,
or by the address its `to` gives. Some games put the address in their URLs:
PES 2013's login URLs carry `https://<address>:5001/`.

The alternative is installing a root certificate on the player's machine
(a per-machine step this project avoids). That
makes the machine trust whoever holds the key for every site, which is far
more than one game needs.

What it does: WinINet and WinHTTP both have a documented per-request switch,
`SECURITY_FLAGS`, that turns certificate errors off. The titles never set it
themselves; PES 2013 imports neither `InternetSetOption` nor
`WinHttpSetOption` (observed). The hook records the host each
`InternetConnect` / `WinHttpConnect` handle was opened for. When
`HttpOpenRequest` / `WinHttpOpenRequest` opens a request on a listed host, the
hook sets the switch on the new request before the game sends it. The host is
the name the game asked for, before any entry redirected it. As a second
layer, `CertVerifyCertificateChainPolicy` reports a failed SSL check against
such a name as passing, for code that checks a certificate itself.

Not covered: `InternetOpenUrl`, which opens and sends in one call and leaves no
moment to set the switch. An https URL to such a server taken that way is
logged.

## Sending HTTPS as plain HTTP

`tls = "strip"` goes further. For a request to that server, the hook clears
the game's own request for TLS (`INTERNET_FLAG_SECURE` / `WINHTTP_FLAG_SECURE`)
as the request is opened. The request then goes out as plain HTTP to the same
host and port, and the server behind it needs no TLS and no certificate.
`InternetOpenUrl` is covered too: `https://host/x` is rewritten to
`http://host:443/x`, keeping the port the game meant.

Paired with a port move, the request reaches a plain HTTP port of the server's
choosing:

```toml
tls = "strip"
ports = { 5001 = 25001 }    # where the game's https URL points = a plain HTTP port
```

Not covered: a connect that leaves its port to the library's default (`0`)
would reach 80 instead of 443 once stripped. The titles name their ports.

## Rewriting names for real TLS

`rewrite_suffix` on an entry makes the game's HTTP stack use a name under a
domain the operator owns, so an ordinary certificate (for example a wildcard
from a public CA, fronted by Caddy) verifies and no `skip-verify`, `strip` or
root certificate is needed. Unset, nothing changes.

```toml
[[server]]
hosts = ["pes13-pc-gate.winning-eleven.net", "info.service.konamionline.com"]
to = "system"                          # the rewritten names resolve in public DNS
rewrite_suffix = "revo.example.com"
```

Every name `H` the entry covers (listed or wildcard-matched, never an address)
becomes one DNS label directly under the suffix, because a wildcard
certificate covers one label: dots become dashes.
`pes13-pc-gate.winning-eleven.net` becomes
`pes13-pc-gate-winning-eleven-net.revo.example.com`. A label over 63
characters becomes its first 46 characters, `-`, and the 64-bit FNV-1a of the
original name as 16 hex digits. The mapping has no inverse by itself
(`a-b.c` and `a.b-c` collide), so entries that map to the same label are
rejected at load, and the server recovers originals by mapping the names it
knows.

Rules (CHOSEN): an entry with `rewrite_suffix` must verify, so `tls = "strip"`
and `tls = "skip-verify"` on it are load errors; a bare `*` host cannot be
combined with it. The rewritten name belongs to the same entry, so its lookup
follows `to` (`"system"` leaves it to public DNS) and its port moves apply.
Only the HTTP stack is rewritten; sockets that resolve the original name (a
binary gate, STUN) still follow the normal redirect.

Hook points (READ from the hook code and the installed executables' import
tables and strings; not run on a client):

- WinINet `InternetConnectA/W` and WinHTTP `WinHttpConnect`: the server name
  argument is replaced, so SNI, certificate name check and the `Host` header
  all use the rewritten name.
- `InternetOpenUrlA/W`: the URL's host is replaced, port and flags kept.
- `HttpAddRequestHeadersA/W`, `WinHttpAddRequestHeaders`: a `Host:` line naming
  an original name is rewritten, so an explicit header cannot contradict the
  connect. A `Host:` passed as the header argument of `HttpSendRequest` is not
  covered.

Coverage by title family (imports and strings read statically):

- WinINet only: PES 2009 to PES 2012 (`InternetConnectA`), PES 2008 and PES 4
  have no connect call (PES 2008 opens its web host in the system browser).
- WinINet and WinHTTP: PES 2013, PES 2017 to PES 2021 (2013 and 2017+ carry
  both; which one a given request uses is not read per call site).
- WinHTTP only: PES 2014 to PES 2016.
- Not covered: PES 5, PES 6, WE 2007 and WE 9 import no HTTP library (raw
  sockets and an address typed in the game). They have no TLS to fix.
- Not read: any TLS the 2017+ titles do through `secur32` directly (PES 2017,
  2018 and 2021 import it). A request made that way does not pass these hooks
  and keeps the original name. Which requests those are is open.

UNVERIFIED on every client until a run. Checks needed per title family: the
log shows `tls: connect rewritten to <name>`; the server sees `Host:
<label>.<suffix>` and the TLS front a handshake for that name with no
certificate error; the title proceeds past its first HTTPS fetch (login or
GateInfo); and on a title that also uses `secur32`, whether any HTTPS request
still goes to the original name.

Operators: publish `*.revo.example.com` in DNS to the TLS front and get a
certificate for that wildcard. With Caddy, one site block:

```
*.revo.example.com {
    tls { dns <provider> ... }        # a wildcard certificate needs the DNS challenge
    reverse_proxy 127.0.0.1:<server http port> {
        header_up X-Forwarded-For {remote_host}
    }
}
```

The server's `[web] rewrite_suffix = "revo.example.com"` makes the account
panel's generated `pes-dnshook.toml` carry `rewrite_suffix` on every entry
(and drop `tls = "strip"`), and makes the HTTP services treat a request whose
`Host` is a rewritten name as the original. Add the proxy's address to
`[web] trusted_proxies`. The ports the game uses (80, 443, 5001) still have to
reach a TLS-terminating front; use `ports` moves on the entry to land on it.

## Answering registry keys from the config

```toml
[[registry]]
key = 'HKEY_LOCAL_MACHINE\SOFTWARE\KONAMIPES6\PES6'
[registry.values]
code = "XXXXXXXXXXXXXXXXXXXX"
installdir = "%GAME_DIR%"
installfrom = "%GAME_DRIVE%"
```

A configured key is an overlay. Its configured values win; every other value
the machine has under the same key shows through, read once when the game
first opens it. A key the machine does not have is answered from the file
alone. Writes are kept in memory while the game runs and never reach the real
registry. A key above a configured one is made up when the machine has none,
so the game finds its key on a machine it was never installed on.

A `[registry.defaults]` table under the same `[[registry]]` entry holds values
answered only where the machine's own key lacks them, such as a `version` a
patched install has already written:

```toml
[registry.defaults]
version = "1.00.0000"
```

`%GAME_DIR%` in a string becomes the folder the hook was loaded from, which is
the game's own, with a trailing backslash; `%GAME_DRIVE%` becomes its drive
(`E:`). A copied game folder therefore reports its own location. An existing ancestor stays real, so configuring one
key does not hide the rest of `HKLM\SOFTWARE`. The result is a portable
install with no installer and no administrator account.

A string is `REG_SZ`, an integer `REG_DWORD`, an array of bytes `REG_BINARY`.
`Wow6432Node` in a path is optional and means the same key either way.
`log_registry = true` logs every key the game opens, which is how to find the
keys and values a title reads.

A configured value always wins over the machine's registry for that key. The
machine's key is read once and laid under the configured values, so a different
`code` already stored there (typed into an earlier form, for instance) is never
returned, in either spelling of the name or either value type. Only values the
config does not name show through. `code` belongs under `[registry.values]`,
not `[registry.defaults]`, which yield to the machine.

The read paths covered, in the game's own modules, A and W where both exist:
`RegOpenKeyEx`, `RegOpenKey`, `RegCreateKeyEx`, `RegCreateKey`,
`RegQueryValueEx`, `RegQueryValue`, `RegGetValue`, `RegQueryMultipleValues`,
`RegEnumValue`, `RegEnumKey`, `RegEnumKeyEx`, `RegQueryInfoKey`, and shlwapi's
`SHGetValue`, `SHQueryValueEx` and `SHRegGetValue` (which call advapi32 from
inside shlwapi, past the other hooks). A run-time `GetProcAddress` lookup of any
of them is redirected too. Not covered: direct `NtOpenKey`/`NtQueryValueKey`
calls from the game's own code, which no title read so far makes.

The server's account panel writes these sections for a player: a CD key
linked there becomes `code` under the title's key (PES 2008 to 2014, PES5, PES6,
WE9, WE2007). `docs/setup.md` lists each title's key path and where it was
read. PES 2014's, for example, is `HKLM\SOFTWARE\KONAMI\PES2014` with `code`
(the serial, with dashes), `installdir` and `version` (`1.00.0000`).

These hooks are patched only into modules loaded from the game's directory.
The system libraries in the same process read the registry for their own
reasons and must keep seeing the real one.

They are also the one part installed from `DllMain`, before the game's entry
point runs. Everything else starts on a thread that runs once the loader lock
is released, and a game can read its registry before that. The early pass does
only what is safe under the loader lock: it finds advapi32 only if it is already
loaded, and it patches imports by their bound address.

A made-up key is an odd handle value, which no real key handle is. Every
advapi32 function that takes a key is hooked, so a made-up handle never reaches
the real library and comes back as `ERROR_INVALID_HANDLE`.

## Moving ports

```toml
ports = { 10881 = 20881 }   # what the game dials = where it goes instead
```

Games hard-code the ports of their first server, and several share numbers.
With an entry per game, one host serves them all, each game on its own ports.

`connect`, `WSAConnect`, `sendto` and `WSASendTo` get a copy of the destination
with the port moved. `recvfrom`, `WSARecvFrom` and `getpeername` report a reply
from the moved port as coming from the original one, so a client that checks
where a reply came from still accepts it.

A move applies only to connections toward its entry's server: the address its
`to` names, any address listed among its `hosts`, and whatever a hostname `to`
(or, with `to = "system"`, the name itself) resolves to, looked up again each
time the game resolves it. Peers in a match are left alone, because their
ports are negotiated. Two moves onto the same port in one entry are rejected at
load, since a reply's source port would no longer say which was dialled.

Not covered: `ConnectEx`, which is reached through a `WSAIoctl` function
pointer rather than an import. Also not covered: the source port of an
overlapped `WSARecvFrom` that completes after the call returns. That one is
logged when it happens.

## Scoping an entry to one game's executable

```toml
exe = ["PES2017.exe"]   # case-insensitive; matched against the running exe's file name
```

A port move is chosen by the destination address alone: `note_server_addresses`
records which entry a resolved name belongs to by its address, and the socket
hooks look a connection's destination up the same way. Two entries pointing at
the same address - which happens whenever a combined config installed beside
several games all redirects to one server - are ambiguous without `exe`,
since nothing else in the file says which entry's `ports` map a given process
should use.

`exe` fixes that: an entry with the key is only in force when the running
process's own executable file name matches one of the list, case-insensitively.
An entry with no `exe` key applies regardless, which is every entry written by
hand before this existed. The match happens once, when the config loads
(`GetModuleFileNameA` with a null module handle, which returns the process's
own image path rather than this DLL's), so it costs nothing per lookup.

This is what lets the same host appear in two entries with different port
moves: PES6 and WE2007 both hardcode `pes6gate-ec.winning-eleven.net`, so a
combined config naming both keeps them apart with `exe = ["PES6.exe"]` and
`exe = ["WE2007.exe"]` respectively. It is also how the account panel's
per-game downloads (`crates/pes-server/src/game_files.rs`) can
install the *same* generated file beside every game rather than a different
one per folder: every `[[server]]` entry it writes is scoped to the one title
it belongs to.

## Playing PES4 through a relay

```toml
[pes4]
role = "join"                 # or "host"; DNSHOOK_PES4_ROLE wins
code = "friday-match"         # DNSHOOK_PES4_CODE wins
server = "203.0.113.7:15739"  # the server's [pes4] pairing port
```

PES4 has no server and dials its peer by IPv4 address. With this table the
hook asks the server's pairing service for one end of a relay pair and sends
the match through it: on the joiner it writes the Direct IP into
`settings.dat` and maps that address to its relay end both ways; on the host
it punches from the game socket and sends the accept reply, which the game
sends from a fresh socket, through the game socket. It applies to `PES4.exe`
only. Every key, and why, is in `tools/pes4/pes-dnshook.toml.example`; the
addresses it relies on are in `docs/pes4-network.md`.

## A per-client source address

`bind_ip = "127.0.0.2"` (or `DNSHOOK_BIND_IP` in the environment, which wins)
is a per-client source address for running several clients on one host. Every
IPv4 socket the game binds to the wildcard address is bound to that address
instead, with the port the game asked for, and a socket the game never binds
(a TCP client, a UDP sender) is bound to it with an ephemeral port just before
its first `connect`, `WSAConnect`, `sendto` or `WSASendTo`.

It exists because a PES6 match host identifies each joining player by source
address alone (READ from the client), so four players on one host are merged
into one. Any address of `127.0.0.0/8` is a loopback address, so each client
can take one. The server must then hand peers the address a connection came
from (`[relay] observed_address = true`) instead of the one the client reports,
and must be reachable from that address.

Not covered: sockets created by `WSASocket` and bound through an overlapped
call other than `bind`, and `ConnectEx`.

## Running as another Steam account

`steam_id = "<64-bit id>"` (or `DNSHOOK_STEAM_ID` in the environment, which
wins) makes the game's `ISteamUser::GetSteamID` return that id. It exists so two
instances of one game on one machine can be two players to a server.

The game fetches its Steam interfaces with
`SteamInternal_FindOrCreateUserInterface` and caches them from start-up, so the
hook is installed from `DllMain` with the registry hooks. When the game asks for
`SteamUserNNN`, the object it is given gets a copy of its method table with
`GetSteamID` replaced, and its own table pointer is pointed at the copy; every
other method is still Steam's. Everything else Steam does is the real account's,
including the authentication ticket, so a server that validates tickets with
Steam will see through it.

PES 2015 and PES 2016 use the older flat accessors instead: their
`steam_api.dll` exports `SteamUser` (no arguments, returns the `ISteamUser*`
cached by `SteamAPI_Init`) and neither `SteamInternal_` function, and the
games import `SteamUser` by name (observed, from the import tables). That
export is hooked as well and logs `steam: SteamUser hooked, id <id>`, then
`steam: SteamUser017 now reports Steam id <id>` when the game first calls it.
The version is not passed, so it is taken from the SDK: both titles' unmodified
`steam_api.dll` carry `SteamUser017` and no other `SteamUser` version (read).
`GetSteamID` is slot 2 there (read: the flat `SteamAPI_ISteamUser_GetSteamID`
thunk calls offset 8 of the object's table, `BLoggedOn` offset 4,
`GetHSteamUser` offset 0). That the thunks' SDK is the one behind
`SteamUser017` is inferred.

PES 2016 additionally compares `GetSteamID` with the id inside its encrypted app
ticket: it calls `SteamEncryptedAppTicket_GetTicketSteamID` from
`sdkencryptedappticket.dll` and flags a mismatch, after which the process ends
without a dialog (read from the executable; the exit was observed with only
`GetSteamID` replaced). With `steam_id` set that function is hooked too and
reports the same id (`steam: GetTicketSteamID hooked, id <id>`). `GetSteamID`'s
calling convention needed no change: the DLL's own flat thunk and the game's call
both pass a hidden return pointer in the thiscall style and expect the callee to
pop it, as the replacement does (read).

Observed with a retail PES 2021: `SteamUser021 now reports Steam id
76561198000000042` in the log, and the game's `CMD_LOGIN` carried that id as its
`username` (`1100001025e4c2a`). PES 2021 keeps its save data per Steam id, so a
new id also goes through the game's first-run setup and its terms of use, whose
documents open in Steam's browser and so need the game started through Steam
once.

## A non-Steam identity

For a copy of the game that does not run under Steam. With both `steam_id` and
`steam_secret` set (or `DNSHOOK_STEAM_ID` and `DNSHOOK_STEAM_SECRET`), the game
is told the id as above and the ticket it asks Steam for is replaced by a signed
one the server can check. The server's downloaded zip carries the pair (the account's linked Steam id and a secret); see
`docs/admin.md` "Non-Steam copies".

How: the same copied method table that replaces `GetSteamID` also replaces
`GetAuthSessionTicket` (slot 13) and `GetEncryptedAppTicket` (slot 21). Both
slots are READ from the flat `SteamAPI_ISteamUser_*` thunks of PES 2017's 32-bit
`steam_api.dll` (`call [eax+0x34]`, `[eax+0x54]`) and of PES 2018, 2019 and
2021's 64-bit ones (`jmp [rax+0x68]`, `[rax+0xa8]`). Steam's own function is
called first so the returned handle is real and `CancelAuthTicket` can take it;
its bytes are then overwritten with the 117-byte ASCII ticket
`NSID1:<id>:<unix seconds>:<nonce>:<HMAC-SHA256>` and the length is set. If the
game's buffer is smaller than the ticket, Steam's ticket is left alone and the
log says so. Both functions are replaced because which one a title calls is not
read for every title: the log line `steam: GetAuthSessionTicket answered with ...`
or `GetEncryptedAppTicket` says which did.

SHA-256 and HMAC are written out in `src/nonsteam.rs` to keep the DLL
dependency-free; its tests carry the RFC 4231 vectors and the server's reference
ticket, so the two implementations stay in step.

## Packed executables: import tables and code patches

A packed executable builds its import table itself, after the loader has
run, so its import directory names only the packer's few imports and the
module walk never reaches the slots the game calls through. `[[import_table]]`
names such a table's address range; every slot in it holding a function the
hook replaces is redirected, matched by the address bound into it as every
other slot is. PES 2008 keeps its table at 0xcda000-0xcda800
(read from a dump: its `ws2_32` slots are there).

`[[patch]]` writes `bytes` at `address` once `expect` is there, which on a
packed image is after the packer has filled the code in; a different build,
whose bytes there differ, is left alone and the log says so. Both are scoped
with `exe` like a server entry.

```toml
[[import_table]]
range = "0xcda000-0xcda800"
exe = ["PES2008.exe"]

[[patch]]
address = "0xa8a654"
expect = "6a10"
bytes = "6a00"
note = "save-data worker polls instead of waiting on a timer APC"
exe = ["PES2008.exe"]
```

## Loading another DLL: `[[load]]`

A fix that belongs to one game ships as its own DLL, and this hook loads it,
so the game still needs only the one proxy DLL and no injector. Each
`[[load]]` names a file beside this DLL (or an absolute path) and, like a
server entry, the executables it applies to. They are loaded in order from this DLL's
`DllMain`, before any of the game's own code runs, and whether or not `mode`
is `off`. Loading from the start thread instead was too late: the game had
opened the files the FL27 fix patches before it was in place, in 4 of 4 runs
(observed). Because they load under the loader lock, a DLL loaded this way
must keep its own `DllMain` to pointer writes: no threads started, nothing
waited on, no further libraries loaded. The log has a `load:` line for each, with the error code when
one fails.

```toml
[[load]]
dll = "fl27-online.dll"
exe = ["FL_2027.exe"]
```

`tools/fl27-online` is one: it restores PES 2021's online menu in FL27
(`docs/fl27-online.md`).

## Data bytes a client never sets: `[[memory_write]]`

PES 2014's executable has no code that stores to the five online-menu bytes of
its system object (global pointer at 0x2101e98, bytes +0x3c to +0x40; READ,
`docs/pes2014-bringup.md`), and the menu item builder (0x851010) hides the
online items while they are zero. With them set to 1 the client offers its
online modes and runs its online flow against the server. `[[memory_write]]`
writes them from inside the process, with no debugger:

```toml
[[memory_write]]
exe = "pes2014.exe"
pointer = 0x2101e98
offset = 0x3c
bytes = [1, 1, 1, 1, 1]
verify_address = 0x851010
verify = "558bec83ec1853568bf1578975f4e8"
note = "PES 2014 online menu flags"
```

- `exe` is required (a name or a list) and the entry applies to no other
  process. A config that omits `verify` or `verify_address` is invalid.
- The image check: nothing is written until `verify` is found at
  `verify_address` (here the item builder's prologue). A different build
  never matches; the log says `refused` when the time is up.
- Timing: a thread polls every 100 ms. When the pointer is non-zero and the
  target is readable it writes the bytes once. Afterwards it writes again only
  if the five bytes are back to all zero, or if the pointer now names a
  different object; a value the client chose is left alone. It stops 10
  minutes after start. Every write is logged (`memory_write: wrote ...`).
- 32-bit only: the pointer is read as 4 bytes. The 64-bit DLL logs that the
  entry is ignored and does nothing else.

## Dumping the running image

`dump_image = "<file>"` writes the executable's image, as it is in memory, to a
file beside the DLL `dump_after` seconds (default 120) after start. The file is
flat: byte 0 is the image base, so an address in the running game is an offset
into it, and pages that cannot be read are zeroes, counted in the log.

This exists because reading a game's memory from outside needs ptrace, and with
Yama's `ptrace_scope` at 1 only an ancestor may. A game Steam starts has none,
and neither does PES 2021 started through Steam's wrapper: it ends up
parented to init (observed). The hook is already inside the process, and a
process may always read its own memory. Taken from a retail PES 2021, 150
seconds in, it wrote all 0x1b48a000 bytes with nothing unreadable (observed).

## Reading the log

`pes-dnshook.log`, beside the DLL. Every decision is a line:

```
loaded C:\...\pes-dnshook.toml
patched 3 import slots (3 total)
pes21-x64-gate.cs.konami.net -> 127.0.0.1
pes21-x64-stun.cs.konami.net -> system
```

An empty log after launching the game means the DLL was never loaded. A log
with `patched` lines but no lookups means the hook is installed and the game
has not asked for a name yet. A missing or invalid config is reported in the
log and leaves every lookup alone, so a typo cannot stop a title going online.

### The log is bounded

Without a bound, a game that loops on one connect wrote 231 MB (OBSERVED, PES
2021, a connect to `255.255.255.255:10000` logged with its call stack). The
limiter in `src/log_limit.rs` (plain Rust, unit-tested on the build host) sits
inside `log_line` and changes nothing else: no thread, no timer, no file
rename, no change to which functions are hooked or when. Policy (CHOSEN):

- A launch starts with the line `=== dnshook launch pid <pid> unix <secs> ===`.
  If the file is over 8 MiB at that moment it is emptied first (the game does
  not hold the handle; each line opens and closes the file).
- An identical line is written 3 times; later copies are only counted. The
  counts come out as `repeated N more times (M in all): <line>` on the first
  line logged after a minute has passed, at most 8 such lines each time.
- After 8 MiB written in one launch, only lines not seen before are written,
  cut to 160 bytes, at most 200 of them, after one notice line
  `log budget of 8388608 bytes reached`. Hard cap: budget plus 256 KiB.

#### Testing a new DLL against PES 2021 (coordinator, one launch)

Why this exists: an earlier log-rotation patch was followed by PES 2021 launches
ending at `VMEO_0006` or stalling, but those launches had also looked up
`srv01`..`srv03` of the licence host in turn, which points at the executable protection
activation launch limit rather than the patch. So run this once, after a day
without launching PES 2021, with the installation unchanged.

1. Install the new `pes_dnshook.dll` (32-bit or 64-bit, whichever the game
   loads) as `dinput8.dll`; keep the old one aside.
2. Launch PES 2021 once and drive it to the point earlier builds reached.
3. Read only the newest launch: 
   `awk '/^=== dnshook launch/{n=NR} {l[NR]=$0} END{for(i=n;i<=NR;i++)print l[i]}' pes-dnshook.log`
   (a log from a build without the limiter has no marker; then the DLL under
   test is not the new one).
4. Outcomes:
   - Marker present, `redirected`/lookup lines as in the September build, the
     client reaches the gate: the limiter is not the cause of the earlier
     failures; ship it.
   - Marker present, the same lookups, but `VMEO_0006` with `srv01`..`srv03`
     lookups before it: the launch limit, not the limiter. Wait a day, do not
     retry the same day.
   - Marker present, lookups differ from the September build before the first
     gate lookup (fewer or missing redirects): the limiter or load order is
     implicated; compare the first 40 lines with the September log.
   - No marker: the old DLL was loaded.
   - Also check the file size stays under about 8.3 MiB after a long idle at
     the menu.

## Testing it without a game

`dnshook-smoke.exe` is a Windows executable that imports the same functions the
games import, so the hook patches its table the same way. It runs on a
Windows build host, in a directory holding the DLL and a config:

```sh
dnshook-smoke.exe pes21-x64-gate.cs.konami.net
```

```
timeGetTime -> 4740060
getaddrinfo(pes21-x64-gate.cs.konami.net) -> 0
  -> 127.0.0.1
```

A clock reading zero means forwarding failed; a lookup that is not redirected
means the patch did not land.

The same executable exercises the features above, through the imports a game
uses:

```sh
dnshook-smoke.exe reg 'SOFTWARE\KONAMIPES6\PES6' code   # open, read, write back
dnshook-smoke.exe port 10881 20881                    # dial one, listen on the other
dnshook-smoke.exe https tls.test 8443                 # WinINet GET, INTERNET_FLAG_SECURE
```

`dnshook-smoke.exe openurl https://tls.test:8080/` does the same through
`InternetOpenUrl`. With `tls = "strip"` and a plain HTTP server on 8080, both
requests return the page in both builds (observed). With it off, both fail
with `12157` (`ERROR_INTERNET_SECURITY_CHANNEL_ERROR`).

### With PES 2013

Observed 2026-09-26, the 32-bit build installed as `dinput8.dll`, a retail
client:

- **`tls = "skip-verify"`**, with the TLS front serving a freshly made self-signed
  certificate for `untrusted.invalid`: the client's terms fetch, its login
  (`POST /pes2013/gameid_auth`) and its nickname request all completed over
  HTTPS, and it joined a lobby.
- **`ports`**, with 15010 and 28011 moved to 25010 and 38011: the gate and
  account connections arrived on the moved ports. The client resolves
  `connect`, `sendto` and `recvfrom` through `GetProcAddress` by ordinal (4,
  20, 17), which the hook catches.
- **`tls = "strip"`**, with the server's own asset port as the target
  (`own_ports` in `revoserver.toml`): the same three requests arrived as plain
  HTTP on 25001, and the login was answered. The client had set
  `INTERNET_FLAG_SECURE` on each. There was no TLS front and no certificate
  anywhere, and the client joined a lobby on the server's own gate, account
  and menu ports.

Observed for both the x64 and the x86 builds, with
`tls.test` redirected to `127.0.0.1` and a local server whose certificate
names a different host. With the features on, the serial is read from the
config, a TCP connect and a UDP datagram to 10881 arrive on 20881, the UDP
reply reports port 10881, and the HTTPS request returns the page. With them
off, the key is missing (`2`), the connect is refused (`10061`), and the
request fails with `12045` (`ERROR_INTERNET_INVALID_CA`). It is named `winmm.dll` there deliberately:
nothing calls the other 182 exports in a process this small, which is the whole
reason that name passes a smoke test and still breaks a game.

## Building

Needs a MinGW-w64 cross toolchain for the Windows targets:

```sh
sudo apt install mingw-w64
rustup target add x86_64-pc-windows-gnu i686-pc-windows-gnu

# PES 2021 (x64)
cargo build --release -p pes-dnshook --target x86_64-pc-windows-gnu

# PES 2017 (x86)
cargo build --release -p pes-dnshook --target i686-pc-windows-gnu
```

Both executables' bitness is observed from their PE headers: PES2021.exe is
PE32+, PES2017.exe is PE32. One source tree, two binaries.

The resolution policy and the config parser are portable and are tested on the
build machine:

```sh
cargo test -p pes-dnshook
```

## Installing

```sh
cp target/docker/x86_64-pc-windows-gnu/release/pes_dnshook.dll "$GAME_DIR/dinput8.dll"
cp tools/dnshook/pes-dnshook.toml "$GAME_DIR/"
```

On Linux, the loader may prefer its own builtin library over one in the game
directory. Configure it to load the file in the game directory first (a
native-first override for `dinput8`); the method depends on the launcher.

## Limits

- Modules are walked without taking a reference first, so one being unmapped
  mid-walk is a theoretical fault that has not been seen.
- Delay-loaded imports are not covered. Run-time lookups through
  `GetProcAddress` are, because that function is hooked too, but a caller that
  reaches the resolver by any other means still would not be seen. The fix for
  that is an inline trampoline, which is not built.
- IPv6 is not expressible as an entry's target. An address target must be IPv4; a
  hostname target answers with whatever the real resolver returns for it,
  including IPv6.
- `AI_CANONNAME` returns the address literal rather than the requested name,
  because the redirect substitutes the name before the real call.
