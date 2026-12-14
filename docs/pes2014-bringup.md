# Bringing up PES 2014

PES 2014 (PC, 2013, the first Fox Engine PES) is the year after the last title
of the 2010-2013 key-value generation. Read on 2026-10-22 from a retail client.
Every fact below is marked READ (from the executable image), OBSERVED (from the
client talking to a socket of ours) or INFERRED.

## What the client is

- The executable's `.text` and part of `.rdata` are encrypted in the file (entropy
  8.0), so the gate host name is not among its strings. The image in memory has
  both decoded, so everything below is read from a copy of that image.
- The image was written with the hook's `dump_image = "pes2014.dump"` and
  `dump_after = 90` (tools/dnshook): 0x1f84000 bytes from the image base
  0x400000, nothing unreadable. `tools/pe32-unmap.py` made it a loadable PE, and
  `tools/ghidra/seed-functions.py` plus `import.sh` with `PE_LOADER=1` and
  `SEED_TEXT_LO=0x401000 SEED_TEXT_HI=0x1a84000` imported it (171,600 seeds).
  `decompile.sh` then answers any address in seconds.
- Registry: `HKLM\SOFTWARE\KONAMI\PES2014` (`code`, `installdir`, `version`),
  answered by the hook from `pes-dnshook.toml`.

## Where it connects (READ)

One record table at 0x200f5f8-0x200f6a8 holds, per region, the info URL, the
gate host, a port and the STUN host:

    http://info.service.konamionline.com/ME288-E1/info/   (+ info_<lang>.txt)
    pes14-pc-gate.winning-eleven.net                      port 0x2332 = 9010
    pes14pcstun-e.winning-eleven.net

The strings sit at 0x1bf0dec-0x1bf0e44. The same port is in every region
record. Also in the image: `http://ntl.konamionline.com/ntl/api/GateInfo.php`
(the NTL discovery call PES 2013 and 2017 share), `http://resic06.konami/...`
(a Konami-internal copy), and a table of internal QA servers
(`pes14immdate_pc:12010` ... `pes14review_pc:13510`, `(INET)pes14ms_pc:9010` at
210.148.52.221, `pes14st_pc:12410`, `pes14sun_pc:12510`, `pes14luna_pc:12610`
at 210.148.52.218) that a debug build offers in a "Select Server" screen.
9010 is the third title in the series whose gate port follows the title year
(2010: 28010, 2011: 4010, 2012: 19010, 2013: 15010).

The client's boot path opens the gate connection by itself right after the
Personal Data wizard ("Establishing communications"), before the user picks any
online mode.

## Frame and keys (READ, then OBSERVED)

It is PES 2013's frame, unchanged:

- Header 8 bytes `[id u16][len u16][counter u32]`, MD5 of header and body, then
  the body; the whole packet XORed with the 4-byte key `5b 9f 2e 64` at
  0x202daf8 (`FUN_00ca00d0`, `frame-reader.c`).
- Body Blowfish-ECB under the 56-byte PES 2013 key, built as 14 immediates in
  `FUN_00c9e740` (0xc9e7ab-0xc9e806; the bytes equal `BLOWFISH_PES2013`).
- Packet ids 0x60, 0x10, 0x20-0x22 and 0x70-0x72 are switched on in the same
  reader, as in PES 2013.

OBSERVED: a PES 2014 client's first frame to a socket of ours passed this
server's digest check, so the XOR key, the digest and the header layout are
right as read.

## The body is not PES 2013's (OBSERVED)

The same first frame, decrypted, is an inner header `[stored len u32][inflated
len u32][flag u8]` (PES 2021's header, with flag 1 = zlib) followed by
**JSON**, not the 2013 `key="value"` text and not MessagePack:

    {"client":"NETCLIENT","lang":"EN","msgid":"CMD_GET_URLLIST","region":"REGION_NA","rqid":2,"svrtype":"GATE"}

The client deflated even this 108-byte object. The image has no MessagePack
code and has `NclJsonMessage`, `NclCompressZlib` and `NclMessage` classes,
which fits. `msgid` names the command, as in 2017 and 2021, where PES 2013 uses
`msg`. A PES 2013 handler stack reading this as text fails at the inner header
("the two length fields disagree: 96 and 99"), which is the first thing this
bring-up saw.

The server now has `BodyFormat::Json` for `Title::Pes2014`
(`pes_proto::kv2021::decode_json` and `encode_body_json`), with the first
client frame as a byte-exact test (`pes-era-keyvalue/tests/pes2014_body.rs`).
What the client accepts in a reply is not established yet; see the run below.

## The gate sequence (OBSERVED)

Against a scratch responder in Python (not `revoserver`), a client from launch
to main menu sent, on one connection to 9010:

| rqid | msgid | body fields |
|---|---|---|
| 1 | `CMD_GET_SVRLIST` | `client`, `lang`, `svrtype=GATE`, `timeout=0` |
| 2 | `CMD_GET_URLLIST` | `client`, `lang`, `svrtype`, `region=REGION_NA` |
| 3 | `CMD_GET_SVRVERSION` | `client`, `svrtype` |
| 4 | `CMD_GET_SVRTIME` | `client`, `svrtype` |

It then closed that connection, opened a second one to the address of the
server list's `MENU` entry and sent `CMD_GET_URLLIST` (rqid 5, `svrtype=GATE`)
and `CMD_GET_GLOBALINFOTITLELIST` (rqid 6, `svrtype=MENU`, `region`). The
client's frame counter is 1 on every frame, including later ones on a
connection. Every reply was `{"msgid":...,"rqid":...,"result":"NOERR"}` plus:

- `CMD_GET_SVRLIST`: `server_num` 4 and `svrlist`, an array of objects with
  `svrtype` (GATE, ACCOUNT, LOBBY, MENU), `svraddr`, `svrport`,
  `max_player_num`, `player_num`, `svrgid`.
- `CMD_GET_URLLIST`: `url_num` 0 and an empty `ulist`.
- `CMD_GET_SVRVERSION`: `version`, `patch_version`, `dlc_version`,
  `eula_version`.
- `CMD_GET_SVRTIME`: `date`.
- `CMD_GET_GLOBALINFOTITLELIST`: `annnounce_info_list_num` 0 (the misspelling
  is the client's) and an empty `announce_info_list`.

Two reply values changed between runs, together, so which one did what is not
separated:

- `dlc_version` "1.00" gave "There is a new Data Pack available. Please select
  [Statistics] > [Data Pack update] on the Top Menu", and the sequence ended
  after rqid 4 with no second connection. Options > Data Version says Version
  1.00, Data Pack "Unimplemented".
- With `dlc_version` "0.00" and `date` as unix seconds (PES 2013's form, where
  the first run had sent a text date) the dialog was not seen and the second
  connection followed.

With the server's PES 2013 text-body handlers instead (no reply it could
parse) the client showed "An unexpected problem has occurred while
communicating with the PES2014 server." with no error code, then also reached
the main menu.

PES 2013's order was `GET_SVRLIST`, `GET_SVRVERSION`, then (on a failed list)
`GET_EULA`, `GET_SVRTIME`, ...; 2014 adds `GET_URLLIST` straight after the list
and asks for the announcement list as `CMD_GET_GLOBALINFOTITLELIST`, PES 2017's
name. PES 2017's `CMD_GET_URLLIST` also carries `patch_version` and
`dlc_version`, 2014's does not.

With these replies the main menu offers MATCH (Exhibition Match, Watch
Exhibition Match), FOOTBALL LIFE (Master League, Become a Legend), COMPETITION
(UEFA Champions League, UEFA Europa League, Copa Libertadores, AFC Champions
League, Cup, League), TRAINING and EDIT, and gear (Options) and power icons. No
online entry is in any of them. Why is read in "Why the main menu is offline"
below.

### Against `revoserver` itself (OBSERVED, 2026-10-22 23:00)

The same boot against a `revoserver` built with `Title::Pes2014`, `BodyFormat::Json`
and the 2017-style gate shapes (`GateHandler::for_title`): all six requests were
answered `NOERR` from PES 2013's gate handlers, no dialog appeared, and the client
reached the same offline main menu. One
warning: the second connection's `CMD_GET_GLOBALINFOTITLELIST` (`svrtype=MENU`)
arrived on the gate listener ("context mismatch; the client was sent to the wrong
service"); the reply was still sent. Versions in that reply were the server's
PES 2013 defaults. See "Server-list addressing" and "Version replies" below for
what the client does with the list and the versions.

## Vocabulary against PES 2013 (READ)

`corpus/pes2014/reference/command-schema.txt` is `tools/pes2017-command-schema.py`
run unchanged on the dump: 192 commands with request and reply fields. Each has
its generated `commandautomake` Base, Option and Result classes (584 `Cmd*`
RTTI names in the image), which is PES 2017's design, not PES 2013's descriptor
arrays. `command-names.txt` (301 names) is `tools/pes2013-command-names.py`,
`command-errors.txt` pairs each command with its error tokens.

Against PES 2013 (`vocabulary-diff-vs-2013.txt`, built from the two schema
files; 2013's side is the proximity-based extractor, so a field difference there
can be an extractor gap):

- Of the 377 `CMD_`/`MSG_` names PES 2013's image has, 212 are also in
  2014's 301 and 161 are not (85 are new in 2014). Missing from 2014: all of the communities
  (`CMD_*_COMMU_*`), friends and mail (`CMD_GET_FRIENDLIST`,
  `CMD_SEND_SHORTMAIL`, ...), the blacklist, `CMD_GET_IPANDPORT` and
  `CMD_SEND_IPANDPORT`, `CMD_JOIN_ROOM`, `CMD_REG_SVRLIST`, `CMD_CONNECT_SVR`,
  the whole Quick Match family (`CMD_START_QUICKMATCH`, `MSG_QUICK_*`).
- 2014 adds the 2017-style matching and session commands, and the 2017
  announcement pair `CMD_GET_GLOBALINFOTITLELIST` and `CMD_GET_INFOBODY` in
  place of 2013's `CMD_GET_TOPINFOLIST`: `CMD_START_MATCHING`,
  `CMD_WATCH_MATCHING`, `CMD_CANCEL_MATCHING`, `CMD_JOIN_ROOM_NTL`,
  `CMD_JOIN_ONLINE_MODE`, `CMD_LEAVE_ONLINE_MODE`, `CMD_SELECT_SIDE`,
  `CMD_TEAM_DATA_SYNC`, `CMD_USER_DATA_SYNC`, `CMD_READY_FLAG`, the GAMERELAY
  family, `CMD_AUTH_ONLINEPASS`, `CMD_GET_CHALLENGECODE`, and more Master League
  commands (`CMD_GET_ML_*`, `CMD_SET_ML_*`).
- The two share 102 command names in the schema; only 17 have the same field
  sets once the envelope fields (`msgid`, `rqid`, `svrtype`, `client`, `result`)
  are set aside. `CMD_CREATE_PLAYER`, `CMD_JOIN_BLOCK`, `CMD_JOIN_COMPLG_MODE`,
  `CMD_LEAVE_LOBBY`, `CMD_SET_GUEST`, `CMD_SET_AVATAR`, `CMD_WATCH_ALIVE` are in
  that group.

So PES 2014 is a hybrid: PES 2013's frame and a lobby built on blocks and
competitions, with PES 2017's generated codecs and JSON/NCL envelope. PES 2013
handlers can answer the commands both share only after the body format is
right, and 2014's matchmaking is the 2017 and 2021 shape (see
`docs/pes2021-matching-sequence.md`), so reuse is a per-command decision, not a
title-level one.

## What was done on the server

- `Title::Pes2014` (`pes-proto/src/title.rs`): id `pes2014`, gate 9010, PES
  2013's frame and roles, support `Verified` (it was `Hypothesised` before
  the 2026-10-23 and 2026-10-24 runs). The startup caveat names the menu flags and the partial rating screen.
- `BodyFormat::Json` in `pes-era-keyvalue/src/envelope.rs`.
- Host names, STUN host and executable name in `pes-server/src/client_config.rs`
  (the generated hook config), `revoserver.toml` titles and `cd_keys` entries,
  and the hook section in `docs/setup.md`.

## Running a client against this

`pes-dnshook.toml` in the game directory carries the registry answers and one
`[[server]]` entry for the four host names with `ports = { 80 = <http port> }`
(the info and GateInfo fetches are plain HTTP on port 80; the gate port needs no
move unless the server runs it elsewhere). Start the client from its game
directory with the hook installed.

First launch: language, difficulty, Personal Data name (the default
"Data 1" is fine), button configuration, support settings (Down to OK), favourite
team and player, then the auto-save notice; later launches go from "Press Any
Button" to the main menu.

## Why the main menu is offline (READ, static; settled)

Settled: the client's executable has no code that sets the five flags, so the
`[[memory_write]]` entry of the dnshook sets them (see "The hook writes the
flags", OBSERVED in "Flags written by the hook, no debugger"). The reading
below is the static evidence for that.

Read on 2026-10-23 from the same dump; tables and addresses in
`corpus/pes2014/reference/online-menu-gating.txt`, decompiles in
`menu-and-server-records.c`.

1. `modeMainMenuOn` and `modeMainMenuOff` do not choose the main menu. They are
   the choice screens under a mode (Competition, Football Life, Master League):
   `MenuModeChoiceBase` (constructor 0x87dd80) loads `modeMainMenuOff.bin`, and
   `MenuModeChoiceOnlineBase` (0x9862d0) loads `modeMainMenuOn.bin`; their
   subclasses (`OnlineCompeMainMenuChoiceBase`, `OnlineMlMainMenuChoice`,
   `MOMLobbyRoomMainChoice`, `OnlineLobbyRoomMainChoice`) are created by the
   online flows. Nothing reads a flag to pick between them; the flow that
   creates the screen is the choice. So there is no "Off to On" switch to flip.
2. The main menu is `TopModeSelect` (constructor 0x853510). Its icons are
   unknown, match, fl, competition, training and edit: there is no online icon.
   The online entries are items inside the MATCH, FOOTBALL LIFE and COMPETITION
   sub-menus and the gear menu, from static tables: `quick` (id 7), `freelobby`
   (8), `multilobby` (9), `masterleagueonline` (24), `compeonline` (50), and
   `info` (0x3e) and `onlinesettings` (0x3f) in the gear menu.
3. The item builder (0x851010) reads five bytes of the global system object
   (pointer at 0x2101e98) and leaves items out of the screen: while `+0x40` is
   zero it skips Quick Match, Free Lobby, Information and Online Settings; while
   `+0x3c` is zero it skips Multi Lobby; `+0x3f` gates item 0x41. The
   constructor (0xbfd140) zeroes all five. This matches what the client shows:
   Match offers Exhibition Match and Watch Exhibition Match only.
4. Not found: the instruction that makes any of the five non-zero. Every
   `call 0xbfca80` site (869) was scanned for stores to those offsets through
   the returned pointer, with and without a window and across early returns;
   the object has no setter methods; stores of the shape `mov [reg+0x40], imm`
   elsewhere belong to unrelated objects (checked for the clusters that looked
   like a five-flag write). So the writer is not a plain store in the image, or
   it reaches the object through a pointer cached elsewhere.
5. What the five bytes are, INFERRED: the same bytes gate a 151-entry table of
   save-flag categories (0x1ffd300, walker at 0x9e81b0): 117 entries sit behind
   `+0x3c`, 6 behind `+0x40`, 7 behind none. They behave as capability classes,
   with `+0x40` the online one.

Candidates for the writer, none excluded by the reading: the result of the
gate sequence (the boot replies all parsed, so it would be a field this server
leaves out or sends wrongly), a Konami ID or sign-in state (the image has
`Intro/IntroSignInReset`, `OnlineLoginKonamiId`), or a licence check. a local client-run script finds it in a
running client: it arms a hardware watchpoint on the five bytes when the object
is built and prints the stack of the first non-zero write.

## Server-list addressing (READ)

- The result handler of `CMD_GET_SVRLIST` (0xa7e600) hands every entry
  (`svrtype`, `svraddr`, `svrport`, `svrgid`) to the connection object (0xab8500),
  which keeps one 0x40-byte record per entry. `max_player_num` and `player_num`
  are parsed and not kept by this path. A record is looked up by type and
  position (0xab6270 returns the address, 0xab6320 the port), so several entries
  of one type are allowed and the client picks among them.
- The connect step looks up exactly three types, from the table at 0x200f050:
  `GATE`, `ACCOUNT` and `MENU`. `LOBBY` entries are stored and never used. A
  `VDPCHAT` entry is handed to a separate routine (0xab8500 compares the type
  with that string); INFERRED to be the chat server registration.
- Address and port come from the entry, so each service must be advertised on
  the address and port its listener is bound to. The list in the OBSERVED
  scratch run gave every entry port 9010; `revoserver` with the deployment
  config (`gate = 9010, account = 9011, menu = 9012, chat = 9013`) lists them
  apart, which `pes2014_advertises_each_service_on_its_own_port` pins.
  `svraddr` is the advertised IP, a numeric address, so the hook's host
  redirects do not apply to it: the client connects to that IP and port
  directly, and the port has to be reachable.
- The MENU connection carries the information fetch of the top menu
  (OBSERVED): `CMD_GET_URLLIST` tagged `GATE` and `CMD_GET_GLOBALINFOTITLELIST`
  tagged `MENU`. A menu service that does not answer them would leave that
  fetch without a reply, so for `Title::Pes2014` the menu service now answers
  the gate's information commands (`MenuHandler::with_gate_info`, same data as
  the gate) and counts a `GATE`-tagged request as its own, which removes the
  context-mismatch warning. Tests: `pes-era-keyvalue/tests/pes2014_menu.rs`,
  built from the six retail request bodies of the 2026-10-22 run.
- The cause of the original warning is settled by the run in "Run against
  `revoserver`" below: the second connection goes to the list's address on the
  GATE entry's port, 9010, not to 9012.

## Version replies

READ: the client's own values are game version `1.00` (string at 0x1c4cf38,
parsed to the integer 100 by the version singleton at 0xc02970) and data pack
`0.00` (Options > Data Version: "Version 1.00", Data Pack "Unimplemented").
The result handler (0xa7e210) stores the four reply strings in the connection
object. OBSERVED: `dlc_version` `1.00` raised the Data Pack dialog and stopped
the sequence, `0.00` did not; `version`/`patch_version`/`eula_version` were
accepted as `1.00.0000`/`1.00.0000`/`1`, and as `1.00`/`1.00`/`1.0`. The reply
is therefore pinned to the client's own values, `Versions::pes2014()` (`1.00`,
`1.00`, `0.00`, `1`); the comparison site itself was not found, so "equal to the
client's own" is the fixed point and not a reading of the rule. An earlier build
overwrote the handler's versions with the defaults in the gate arm of
`main.rs` (`GateProfile::info` replaces the whole `GateInfo`); that is fixed.

## Run against `revoserver` with the full sample entry (OBSERVED, 2026-10-23)

Server: `Title::Pes2014` with `ports = { gate = 9010, account = 9011, menu = 9012,
chat = 9013 }`; all four listeners bound. The list advertised GATE 9010, MENU
9012, ACCOUNT 9011 and VDPCHAT 9013 at the server's IP. Hook config: the four
host names redirected, plain HTTP on port 80 moved to the server's HTTP port.

Run 1, no debugger (steps 1 to 4 above):

1. The four requests of the first connection (`CMD_GET_SVRLIST`,
   `CMD_GET_URLLIST`, `CMD_GET_SVRVERSION`, `CMD_GET_SVRTIME`, rqid 1 to 4) were
   answered `NOERR`; the version reply was `1.00`, `1.00`, `0.00`, `1`.
2. The second connection did not arrive on 9012. The hook's connect log shows
   the first connection to the gate host name (127.0.0.1:9010) and the second
   to the advertised address on **port 9010** (192.168.0.149:9010), and a socket
   listing during the run showed one connection on 9010 and none on 9011, 9012
   or 9013. `CMD_GET_URLLIST` (rqid 5, `svrtype=GATE`) and
   `CMD_GET_GLOBALINFOTITLELIST` (rqid 6, `svrtype=MENU`) were answered `NOERR`
   by the gate listener, with the same "context mismatch" warning as before.
   So the reading "the client takes the port from the MENU entry" is wrong for
   this fetch: the address is the list's, the port is the GATE entry's, and the
   MENU-tagged request travels on it. INFERRED: the MENU, ACCOUNT and VDPCHAT
   entries are used only by later flows (sign-in, lobby), which the offline
   menu never starts.
3. No connection to 9013 (VDPCHAT) in this run.
4. No Data Pack dialog; the main menu appeared. MATCH offered Exhibition Match
   and Watch Exhibition Match only (OBSERVED, screenshot read).

Run 2, under a gdb session with a local client-run script:

- With a 5 s delay the executable was not yet running on one launch and had
  already built the system object on another, so no `[SYS]` line came from the
  constructor breakpoint. The spec now also reads the object's global pointer
  (0x2101e98) at attach time and arms the watchpoints on the object it finds
  (`[SYS] object already built at ...`); a delay of 8 s attached after the
  object existed (0x47758f8 in that run).
- `[TOP] builder: flags 3c=0 3d=0 3e=0 3f=0 40=0` when the main menu was built
  (stack: 0x851010 from 0x853a98, 0x82fd4f, 0x5803e4). All five flags were zero
  at build time, so nothing wrote them between the object's construction and
  the menu, whichever side of the attach the write would have fallen on.
- No watchpoint fired through the title screen, the gate sequence, the main
  menu and the MATCH sub-menu (still Exhibition Match and Watch Exhibition
  Match). There is no writer on the boot path to decompile. The flags are set,
  if by the client, by something after the boot: a sign-in or Konami ID flow,
  or a path the offline menu never starts. The gear menu, FOOTBALL LIFE and
  COMPETITION were not opened under the watch.

## Reading the flag writers and the connect step (READ, 2026-10-23)

Details and addresses in `corpus/pes2014/reference/online-menu-gating.txt`.

- The five bytes are per-feature switches: +0x40 gates Quick Match, Free Lobby,
  Information and Online Settings; +0x3c Multi Lobby; +0x3d Master League
  Online; +0x3e Competition Online; +0x3f one more gear-menu item (id 0x41).
  So the FOOTBALL LIFE and COMPETITION entries are gated by their own bytes and
  need no separate trace to know they are hidden.
- No store in the image writes any of them except the constructor's zeroing.
  The only functions that both reach the object and store at those offsets
  write other objects (14 checked). A write by a block copy, or by code outside
  `.text`, is not excluded. There is therefore no reply field, login result or
  setting that the code visibly turns into +0x40, and no client run was spent
  on a prediction that does not exist.
- The connection to the list's GATE entry is what the client makes after the
  first gate connection: the connect step looks the target up by a type string
  held in the connection state (0xacb3e2-0xacb423) and nothing else reads a
  record's port. The MENU entry was not used by the boot path in the run above,
  so the gate listener now answers a `MENU`-tagged request for PES 2014
  (`GateHandler::serves`, test `the_gate_answers_the_menu_tagged_announcement_request`).
  Why the state names GATE for it is not read.

## Further reading of the flag object (READ, 2026-10-23)

Details in `corpus/pes2014/reference/online-menu-gating.txt`. The object is a
scene/mode descriptor (display size, a scene id that indexes a 0x3a-entry
table), and the five bytes are read by the item builder, the save-flag walker
(0x9e8170: save-flag categories 1 to 5 take effect only when the matching
byte is non-zero; 117 of 151 entries are category 1) and four small
consumers. Nothing writes them: no setter among the class's methods, no block
copy into the object (the 0x104-byte allocation is only ever constructed, the
`rep movs` sites near the class copy container elements), and the global
pointer is stored once by the constructor and cleared once by the destructor.
None of the boot replies has a field that could carry a flag
(`command-schema.txt`: the server list, URL list, version, time and
announcement replies hold addresses, URLs, versions and titles only).

### Whole-session watch (OBSERVED, 2026-10-23)

a local client-run script run from before the title screen
through the main menu, MATCH, FOOTBALL LIFE (Master League, Become a Legend and
its New/Load), COMPETITION and Options, with watchpoints on the global
pointer, the flag bytes and the scene id (+0x20):

- The scene id is the control: its watchpoint fired for each scene change
  (2 at the rating screen, 3 at the title, 4 and 5 for the main menu, 54 for
  Options), so the hardware watch does see writes in this client.
- The global pointer was never rewritten: the object at 0x47758f8 lives for the
  whole session.
- The flags read 0,0,0,0,0 at the one build of the top menu, and no watchpoint
  fired on them in any menu. Options lists Personal Data Settings, System
  Settings, Soundtrack, VS COM Record, Your Favourite Team, Replay Playback,
  Credits, Data Pack details and Data Version: no Information or Online
  Settings. COMPETITION and FOOTBALL LIFE show only their offline entries.
- The boot gate sequence (six requests) is made after "Press Any Button" at
  the title ("Establishing communications"), not at launch.

So nothing in the offline menu flows writes the flags, which settles the
question for this client state: the flags are not set by the boot replies, the
title, the main menu or any sub-menu reachable without them.

### The hook writes the flags

This title's client needs the five bytes at system object + 0x3c to + 0x40 set
to 1 for its online modes, and its executable has no code that sets them. The
dnshook `[[memory_write]]` entry does what the gdb poke did, with no debugger:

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

It is scoped to `pes2014.exe`, writes only after the item builder's prologue
(0x851010) matches `verify`, polls the pointer at 0x2101e98 every 100 ms, writes
once the object exists, writes again only if the five bytes return to zero or
the pointer names another object, and stops after 10 minutes. Each write is a
`memory_write:` line in `pes-dnshook.log`. The account panel's generated
`pes-dnshook.toml` carries the same entry for the PES 2014 folder. OBSERVED in a
retail client run ("Flags written by the hook, no debugger").

### Flags forced to 1 (OBSERVED, 2026-10-23)

a local client-run script sets the five bytes to 1 when the
item builder starts. The Match menu then lists Exhibition Match, Ranking Match,
Friendly Match Lobby, Team Play Lobby and Watch Exhibition Match
, and the side icons gain an
Information (i) and an Online Settings (globe) entry beside Options and Exit.
Ranking Match is the table's `quick` entry (help text "Play against friends and
rivals online to contest the coveted No.1 ranking"), Friendly Match Lobby is
`freelobby` and Team Play Lobby is `multilobby`.

Choosing Ranking Match goes to the controller-assignment screen, then shows
"Testing Network Environment" with the ESRB notice "Online Interactions Not
Rated by the ESRB" and "Establishing communications". The client then posts
`GateInfo.php` over plain HTTP (title_code `PES2014`, locale `US`, version
`1.00`, extra `WIN`), which this server refuses with 501 as it does for PES
2013, and then shows an error dialog ("Unable to send or receive Data." in the
later runs, which are the ones read from screenshots). No request reached the
gate or any other listener after that. The later run ("With the menu flags
set" below) shows the cause: the client next fetches the user agreement from
the asset port, and with no listener there it stops at this dialog; the 501
does not stop it.

Why the client has the flags clear on its own: see "Start-up inputs and the
flag writer" below. Nothing the client does before this point sets them, and
none of its start-up inputs reaches them.

### Start-up inputs and the flag writer (READ, 2026-10-23)

The start-up code was read from the image (0x585330, 0x588040, 0x588960,
0x588af0, 0x586ef0, 0x586f60, 0xc03890, 0xc04040) to see whether an input this
setup does not provide could feed the five bytes. None does.

- Registry. `RegOpenKeyExW`, `RegQueryValueExW` and `RegCloseKey` each have one
  call site in the whole image, in the wrapper at 0xc03890. Its only caller is
  0xc04040, which reads the value `code` of `HKLM\SOFTWARE\KONAMI\PES2014`
  (strings at 0x1c4d7ac and 0x1c4d7c4), keeps its letters and digits and returns
  it. 0xc04040 is called only from 0x586ef0 and 0x586f60, both inside the
  start-up check 0x588040, which shows an error box (message ids 0x6d when
  0x586ef0 fails, 0x7a when 0x586f60 fails) and exits. 0x586ef0 is true when the
  string is non-empty; what 0x586f60 tests in it (0xc03f40) was not read. The
  values `installdir` and `version` are not read by the executable at all.
  `code` gates start-up and nothing else.
- Settings file. 0x588960 reads `<Documents>\KONAMI\Pro Evolution Soccer
  2014\settings.dat` (0x168 bytes at 0x20e2988; magic `WECF` and 0x67; a missing
  or mismatched file is replaced by defaults in 0x588af0: 0x500 x 0x2d0, mode
  bits 0x3c, then five 0x40-byte profile slots of a 16-byte id and a 24-wide-char
  name). 0x585330, which builds the system object (0xbfd270) right after, copies
  from it only the display mode (+0x08), the window flag (+0x0c, +0xbd) and the
  width and height (+0x18, +0x1c), and stores the settings address at +0xb8.
  Nothing from the file reaches +0x3c..+0x40.
- Information text. 0xad2700 builds the URL and 0xb939a0 downloads up to 0x4000
  bytes into the task object at +0x58 (20 s timeout). The task state machine
  (0xb93ba0) passes the text, as a string, to a field at +0x40 of the object
  behind the singleton at 0x20fb808 (accessor 0xa0d5c0), and turns the
  download's success or failure into one of the transition names `proceed`,
  `error` or `return` (strings 0x1c3304c-0x1c3305c, handed to 0xb25e80). The
  text is shown, and its result picks a transition. It does not set a flag.
- Command line. The image has no command-line option for online mode; the
  option-like strings (`-training`, `-edit`, `-pes`, `-ucl`) are competition
  names.
- Online pass. `has_onlinepass` and `registration_code` are request fields the
  login sends (strings at 0x1d62270, 0x1d62338); `CMD_AUTH_ONLINEPASS` and
  `ERR_ONLINEPASS` are in the vocabulary. They are reached from the login
  screen, after the menu, and no code path from them writes the system object.

The writer was searched for a second time with other shapes than the first pass.
All of these found nothing that stores to the five bytes of the system object
(global 0x2101e98, whose only references in the image are the accessor 0xbfca80,
the constructor 0xbfd140, the destructor 0xbfd200, a null test at 0xbfd2a6 and
two loads at 0xbfd2c4 and 0xbfccf6):

- Every function that calls the accessor and stores at `[reg+0x39..0x40]`, with
  any operand width and with or without an index register, 20 functions; each
  writes another object (a std::list node, a record built at 0x7ed1xx, the
  system-information record at 0x1fbda48, the match-data builder 0xb01920, a
  record returned by 0xc11e10 in 0x839690, and the like).
- The 49 distinct functions the accessor's result is passed to as `this` within
  14 instructions: none stores at +0x3c..+0x40.
- `lea` of `[reg+0x30..0x40]` in the functions that call the accessor, in case
  the bytes are filled through a block write: none is the system object.
- The scene id (+0x20) is written inline, `call 0xbfca80; mov [eax+0x20], N`, by
  about forty scene constructors (TopModeSelect writes 5 in 0x853510). Those are
  the only inline stores to the object outside its own class, and none writes
  +0x3c..+0x40.
- Tables of the offsets 0x3c..0x40 in .rdata or .data that a data-driven loader
  could use: the only matches are plain numeric sequences, none referenced from
  code that touches the object.

So the executable in this image has no writer of the five bytes. The bytes can
be non-zero only through a write from outside the code that was dumped, and the
two ways that are known to work are a debugger poke (OBSERVED above) and, not
tried, a patch of the builder or a hook that writes the bytes once the object
exists. Neither the server nor the registry answers can supply them. The
executable's file is packed, and the image was written once, at 90 seconds. What
would show a later change to the code is the comparison below.

Client run that would test the one open possibility (not run): a later code
change, for example code that is decrypted or patched only when a state is
reached.

1. Start the client with the hook's `dump_image` writing at 90 seconds as before
   and, in a second run on the same build, at a later time chosen after the gate
   sequence has completed and the client sits at the Match menu (about 400
   seconds).
2. Compare the two files over the code range 0x401000-0x1a84000 with `cmp -l`
   and count the differing bytes.
3. No difference: the code does not change at run time, and the flags have no
   writer in this executable; the online menu needs a write from outside, so the
   next step is the hook-side write (a `[[menu_flags]]`-style entry that sets
   the five bytes when 0x2101e98 is non-zero), checked by Match listing Ranking
   Match, Friendly Match Lobby and Team Play Lobby with no debugger attached.
4. Differences: take each differing range, decompile it from the later image and
   search it for stores at `[reg+0x3c..0x40]`; the addresses give the writer and
   what feeds it.

PES 2013's top menu was not compared in this pass: no PES 2013 image was
available, and the PES 2013 documents record its online entries without any
gate.

## Commands: where each one is answered (READ field lists, INFERRED values)

`crates/pes-era-keyvalue/tests/pes2014_gap_report.rs` holds every name of
`corpus/pes2014/reference/command-names.txt` (297) against the chain a PES 2014
listener runs and writes `corpus/pes2014/reference/gap-report.txt`. The chain is
PES 2017's (`pes2021::profile(Title::Pes2014, ...)`), because 2014's matching,
rooms, blocks and competition entries carry PES 2017's request fields
(`vocabulary-diff-vs-2013.txt`: of the 102 names 2013 and 2014 share, 17 have the
same field sets; against 2017 most requests are identical), with PES 2013's
writers where the 2014 decoder reads the 2013 field list.

Every service the server advertises (gate, account, menu, lobby, chat) serves
that one chain, since the client's use of the ACCOUNT, MENU and VDPCHAT entries
has not been seen (above) and a role bound to a narrower chain answers the
others with a context mismatch.

Evidence. Field lists are READ: the generated codecs of the client (192 commands
have a class; 105 names have none). Values are INFERRED from the sibling whose
handler answers. A reply leaves the connection pruned to the fields the 2014
decoder reads for that command (`pes2018_reply::conform_for`), and a list the
decoder reads beside its count (`x_num`, `x`) is written empty when the handler
had nothing. The tests (`pes2014_account.rs`, `pes2014_lobby.rs`,
`pes2014_match.rs`, `pes2014_quick.rs`, `pes2014_competition.rs`) send each
request through the real JSON path (`pes2014_net`), refuse a request field the
2014 encoder does not write and a reply field its decoder does not read.

What 2014 answers differently from the 2017 chain it is routed through
(each is a READ difference between the schemas):

- `CMD_SET_CURRENTPLAYER` and `CMD_GET_SERVER_ENV` are PES 2013's field lists,
  written by the 2013 writers. The usable team list is 2013's, CHOSEN until 2014's
  team database is read: an empty list sent a 2013 client's match to "communications
  lost" at kickoff.
- `CMD_GET_PLAYERINFO` is the 2010-2013 card (`name`, `xuid`, `is_login`, `match_num`,
  `birthmonth`, `teamLog`, ...), not 2017's nested records.
- The result push `CMD_WATCH_GAMEADDPOINT` and the list `CMD_GET_GAMERESULTS` are
  PES 2013's; the opponent of a player who gives up gets `CMD_WATCH_GIVEUP` and the
  result.
- `CMD_SET_MATCHREJECTPID` names the player in `pid` (2013's form; 2017 has
  `reject_pid`).
- Kept per player: the game plan per `mode` and per `league` (`CMD_SET_GAMEPLAN`,
  `CMD_SET_ML_GAMEPLAN`; a plan never saved is `ERR_DATANOTFOUND`, 2013's reading),
  the avatar (`CMD_SET_AVATAR`, `CMD_GET_AVATAR`), and the Konami ID
  (`CMD_SET_KONAMIID`, `CMD_GET_KONAMIID`, name-only commands answered as 2013's).
- `CMD_LOGIN` carries `first_login`, READ as text (a number fails the decoder's type test);
  INFERRED `YES` or `NO`, CHOSEN `NO`.
- `CMD_START_MATCHING` carries `try_info{ try_count, ping, ping_add }` (READ: a record of
  three numbers), the values PES 2013's Quick Match tolerances (3, 100, 50; OBSERVED there,
  CHOSEN here).
- `CMD_SET_PLAYERPROFILE` keeps the birth month and day, country, area and nickname id
  (`pes2021_social.rs`, `PROFILE_EXTRA_KEY`) and the card returns them. The card's
  decoder tests `country` for a number and `favoriteTeam` and `favoritePlayer` for text
  (READ, 0x16ad400), the reverse of PES 2013's writer, so those three are set by type
  for 2014. The same decoder reads the player's Master League team (`league`, `capacity`,
  `total_capacity`, `capacity_lv`, `team_power_lv`, `team_name`, `base_team_id`,
  `team_power`, `team_funds`, `team_resource`, `ml_team_record`), written by
  `pes2014_ml::write_card`.

Status column: `world` is rendered from the World's shared state; `served` is
answered by a handler from stored state or configuration; `ack` is a result alone,
which is all the decoder reads; `open` is acknowledged with fewer fields than the
decoder reads, or is a name with no codec class; `peer`, `http` and `console` are not
commands this server answers on the key-value connection (relay records between
members; query-string requests to the asset service; PlayStation and Xbox names).

Counts (297): world 37, served 110, ack 23, open 97 (96 names with no codec class,
`CMD_WATCH_SERVERMATCHEND`, which is rendered and which nothing sends), peer 18,
http 8, console 4.

### World pushes and block watches (READ field lists, INFERRED triggers)

`crates/pes-era-keyvalue/src/pes2014_pushes.rs` holds the pushes that name a way
a match or competition ends and the table `PUSHES` of every push with the World
message that sends it. `tests/pes2014_pushes.rs` makes each happen through the
real JSON path and fails on one that is never sent; the gap report names them
from the same table (`PUSH: sent when ...`). The meaning of each is PES 2013's
(`docs/pes2013-in-match.md`, the table of server follow-ups); no client has
received any of the new ones.

| Push | Sent when | Fields (READ) |
|---|---|---|
| `CMD_WATCH_TEXTCHAT` | a chat line is posted | `channel`, `from_pid`, `name`, `statement` |
| `CMD_WATCH_ROOMSTATE` | the room changes owner or phase | `event`, `owner_pid`, `state` |
| `CMD_WATCH_ENTRY_GAME` | a player enters or leaves the match or the room | `entry_count`, `entrygame[pid, entryNum, gameNum]` |
| `CMD_WATCH_DECIDE_GAMEENV` | the owner sets the match settings | `game_env` and its settings |
| `CMD_WATCH_NOTICE`, `CMD_WATCH_SYSTEM_NOTICE` | a notice is sent in the room or by the system | `data` |
| `CMD_WATCH_GAMERELAY_CHECK_RES` | the relay check is judged | `error_code` |
| `CMD_WATCH_GIVEUP` | the opponent gives up | none |
| `CMD_WATCH_INJURYGAMEEND` | a match ends with a side left without players | `win_side` |
| `CMD_WATCH_FORFEITEDGAMEEND` | a match ends because the opponent was lost | none |
| `CMD_WATCH_OWNGOALGAMEEND` | a match ends for deliberate own goals | none |
| `CMD_WATCH_ABNORMALEND` | a match ends abnormally | `reason` (`UNKNOWN`, the World does not keep which) |
| `CMD_WATCH_GAMEADDPOINT` | a match is decided | PES 2013's result list |
| `CMD_WATCH_COMPLG_MATCH_START_TIME`, `_MATCH_START` | a competition tie is ready | `is_waiting_time`, `match_start_time`; `is_match_start`, `time_limit` |
| `CMD_WATCH_COMPLG_END_MATCH` | a tie is decided | `win_pid`, `end_kind`, `is_pk`, `is_draw` |
| `CMD_WATCH_COMPLG_END_PRE`, `_END` | qualifying ends; the competition ends for a player | `is_pre_end`; `end_kind`, `is_disqualified`, `my_last_result` |

The four end notices (injury, forfeited, own goal, abnormal) precede
`CMD_WATCH_GAMEADDPOINT` to every player of the match, the reporter included
(the World's `MatchResult` goes to all; PES 2013 sends the notice to the peer).
A lost opponent in a room match arrives as `MatchResult` with `DISCONN_FORFEITED`
(the World settles it directly), so the forfeited notice and the result arrive
together, where PES 2013 had the survivor report `CMD_SET_FORFEITEDGAMEEND` itself.
The competition pushes are PES 2013's renderer (`pes2013_compe::render`) with the
2014 fields added and yes/no as `YES`/`NO`; nothing runs a competition for
PES 2014 yet (the entries are PES 2017's, empty), so they are rendered and
tested by message and sent by no request. `CMD_WATCH_SERVERMATCHEND`
(`limit_time`) is rendered by `pes2014_pushes::server_match_end`; nothing in the
World ends a running match by the clock.

Requests added in the same step:

- `CMD_REQWATCH_BLOCK` (`rooms`, PES 2014 only): reads `block_id`; replies with
  the record `block{block_id, block_user_count}`. The block is the World's
  lobbies together, so the count is the sum of their occupants (INFERRED); the
  watch is pushed again when a player arrives in or leaves the watcher's lobby.
- `CMD_REQWATCHL_BLOCK_MATCH_LIST` (`rooms`, PES 2014 only): the lobby's room
  matches under way, which the room list hides (`Command::ListMatches`),
  as a list keyed by `room_id` with `room_name`, `match_id` (the room id,
  CHOSEN), `game_phase` and `home` and `away` records (`name`, `pid`,
  `team_id`, `score[score_1st .. score_pk]`). The nesting of a side is
  INFERRED from PES 2013's tie record; `npid` and `xuid` are left out.
- `CMD_GET_GAMERELAY_QUALITYCHECKLIST` (PES 2018's feature table, now also
  PES 2014): `quality_check_data_list` empty with `quality_check_data_num` 0 and
  both thresholds 0 (CHOSEN; this server runs none of Konami's relays).

The same sequence the two-client run sent, replayed against this server
(`tests/pes2014_pushes.rs`): create, join, the owner's `CMD_SET_GAMEENV`,
`CMD_SET_GAMEMEMBER`, the entries, the phase reports, the result and both
`CMD_LEAVE_GAME` give `CMD_WATCH_ENTRY_GAME`, `CMD_WATCH_DECIDE_GAMEENV`,
`CMD_WATCH_ROOMSTATE` (`SETENV`, then `RESULTWAIT`), the room list updates and
`CMD_WATCH_GAMEADDPOINT`. Not produced: a `WAITING` room state after both players leave the game.
The World settles it on a tick once the last player asks for the room's addresses
or entries (`returned_to_room`), which PES 2017 does after a match; what PES
2014 sends after `CMD_LEAVE_GAME` was not logged, so whether that tick is ever
armed for it is open.

### Gate and boot

| Command | Handler | Reply shape from | Evidence | Status |
|---|---|---|---|---|
| `CMD_CHECK_CHEAT` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_CHECK_STRING` | account | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_COMMON_HTTP` | catalog | acknowledgement | NAME only | open |
| `CMD_DISCONNECT` | gate | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_DLC_FILELIST` | - | - | - | http |
| `CMD_GET_GLOBALINFOTITLELIST` | news | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_INFOBODY` | news | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_MAINTENANCE_INFO` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_PRIVATEINFOTITLELIST` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_SVRLIST` | gate | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_SVRTIME` | gate | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_SVRVERSION` | gate | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_URLLIST` | gate | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_SEND_HEARTBEAT` | gate | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_SET_DLC_CHECK_RES` | catalog | acknowledgement | NAME only | open |

### Account, login and player

| Command | Handler | Reply shape from | Evidence | Status |
|---|---|---|---|---|
| `CMD_AUTH_GAMEID` | account | 2017/2021 | name only, INFERRED | served |
| `CMD_AUTH_NPTICKET` | - | - | - | console |
| `CMD_AUTH_ONLINEPASS` | schema | acknowledgement | fields READ (result only) | ack |
| `CMD_CREATE_PLAYER` | account | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_DEL_PLAYER` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ADDITIONALNICKNAMELIST` | schema | acknowledgement | NAME only | open |
| `CMD_GET_AVATAR` | settings | 2013 | fields READ, values INFERRED | served |
| `CMD_GET_AVATAR_HTTP` | - | - | - | http |
| `CMD_GET_CHALLENGECODE` | account | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_DIVISIONUPDATE` | account | 2017/2021 | name only, INFERRED | served |
| `CMD_GET_FRIEND_PES_INFO` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_GAMEPLAN` | settings | 2013 | fields READ, values INFERRED | served |
| `CMD_GET_KONAMIID` | settings | 2013 | name only, INFERRED | served |
| `CMD_GET_MANNER_WARN` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_NORMALEND_RATE` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_PLAYERINFO` | social | 2013 | fields READ, values INFERRED | world |
| `CMD_GET_PLAYERLIST` | account | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_PLAYER_TRANSFER` | ml | Master League | fields READ, list empty (SEAM) | served |
| `CMD_GET_POSITION_RATING` | ml | Master League | fields READ, list empty (SEAM) | served |
| `CMD_GET_SERVER_ENV` | menu2021 | 2013 | fields READ, values INFERRED | served |
| `CMD_GET_UNLOCKEDNICKNAMELIST` | catalog | acknowledgement | NAME only | open |
| `CMD_LOGIN` | account | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_REC_STATISTIC` | catalog | acknowledgement | NAME only | open |
| `CMD_SEND_CPUKIND` | schema | acknowledgement | NAME only | open |
| `CMD_SEND_FRIENDREQ` | catalog | acknowledgement | NAME only | open |
| `CMD_SEND_NICE` | catalog | acknowledgement | NAME only | open |
| `CMD_SEND_NICE_TEAMRANK` | catalog | acknowledgement | NAME only | open |
| `CMD_SEND_PSID` | - | - | - | console |
| `CMD_SET_AVATAR` | settings | 2013 | fields READ, values INFERRED | served |
| `CMD_SET_CHATENABLE` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_CURRENTPLAYER` | menu2021 | 2013 | fields READ, values INFERRED | served |
| `CMD_SET_GAMEPLAN` | settings | 2013 | fields READ, values INFERRED | served |
| `CMD_SET_KONAMIID` | settings | 2013 | name only, INFERRED | served |
| `CMD_SET_LANGUAGE` | account | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_SET_MYPES` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_SET_NICKNAME` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_PLAYERPROFILE` | social | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_SET_POSITION_RATING` | schema | acknowledgement | fields READ (result only) | ack |
| `CMD_SET_TEAMRANK_EVALUATION` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_TRACKRECORD` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_XNADDR` | - | - | - | console |
| `CMD_SET_XSESSION` | - | - | - | console |

### Lobby, blocks, rooms and chat

| Command | Handler | Reply shape from | Evidence | Status |
|---|---|---|---|---|
| `CMD_CHANGE_ROOMNAME` | catalog | acknowledgement | NAME only | open |
| `CMD_CREATEJOIN_ROOM` | rooms | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_GET_BLOCKLIST` | menu-generic | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_IPANDPORT_NTL` | rooms | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_GET_LOBBYINFO` | rooms | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_LOBBYLIST` | rooms | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_JOIN_BLOCK` | menu-generic | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_JOIN_INVITEDSESSION` | catalog | acknowledgement | NAME only | open |
| `CMD_JOIN_LOBBY` | rooms | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_JOIN_ROOM_NTL` | rooms | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_JOIN_SESSION` | catalog | acknowledgement | NAME only | open |
| `CMD_KICK_ROOMMEMBER` | catalog | acknowledgement | NAME only | open |
| `CMD_LEAVE_BLOCK` | schema | acknowledgement | fields READ (result only) | ack |
| `CMD_LEAVE_LOBBY` | rooms | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_LEAVE_ROOM` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_READY_START_SESSION` | catalog | acknowledgement | NAME only | open |
| `CMD_REQWATCHL_BLOCKPLAYERLIST` | catalog | acknowledgement | NAME only | open |
| `CMD_REQWATCHL_BLOCK_MATCH_LIST` | rooms | 2017 list, World | fields READ, values INFERRED | world |
| `CMD_REQWATCHL_ROOMLIST` | rooms | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_REQWATCHL_ROOMPLAYERLIST_NTL` | rooms | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_REQWATCH_BLOCK` | rooms | 2017 record, World | fields READ, values INFERRED | world |
| `CMD_SEND_ALIVE` | catalog | acknowledgement | NAME only | open |
| `CMD_SEND_ALIVEPLAYER` | schema | acknowledgement | fields READ (result only) | ack |
| `CMD_SEND_IPANDPORT_NTL` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_SEND_NOTICE` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_SEND_SYSTEM_NOTICE` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_SEND_TEXTCHAT` | rooms | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_SET_GUEST` | rooms | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_START_SESSION` | catalog | acknowledgement | NAME only | open |
| `CMD_UPDATE_ROOMSTATE` | catalog | acknowledgement | NAME only | open |
| `CMD_UPDATE_ROOMSTATE_SESSION` | catalog | acknowledgement | NAME only | open |
| `CMD_WATCHEND_LOBBY_MATCH_LIST` | catalog | acknowledgement | NAME only | open |
| `CMD_WATCH_ALIVE` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_WATCH_FORCELEAVEROOM` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_WATCH_NOTICE` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_ROOMSTATE` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_SYSTEM_NOTICE` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_TEXTCHAT` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |

### Quick Match and matching

| Command | Handler | Reply shape from | Evidence | Status |
|---|---|---|---|---|
| `CMD_CANCEL_DECIDE_QUICKMATCH` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_CANCEL_MATCHING` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_CANCEL_QUICK_GAMEBEGINNING_HOPE` | catalog | acknowledgement | NAME only | open |
| `CMD_CANCEL_STARTQUICKMATCH` | menu2021 | 2017/2021 | name only, INFERRED | served |
| `CMD_CANCEL_STARTQUICKMATCH_NTL` | menu-generic | 2017/2021 | name only, INFERRED | served |
| `CMD_CANCEL_WIDGET_MATCHING` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_MATCHID` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_QUICKMATCHOPTION` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_WIDGET_PLAYEDUSERLIST` | catalog | acknowledgement | NAME only | open |
| `CMD_JOIN_ONLINE_MODE` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_LEAVE_ONLINE_MODE` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_SEND_MATCHING_CHECK_RES` | schema | acknowledgement | fields READ (result only) | ack |
| `CMD_SEND_QUICK_GAMEBEGINNING_HOPE` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_QUICKMATCHOPTION` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_START_MATCHING` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_START_WIDGET_MATCHING` | catalog | acknowledgement | NAME only | open |
| `CMD_WATCH_MATCHING` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_WATCH_MATCHING_CONDITION` | menu-generic | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_WATCH_WIDGET_MATCHING_RES` | catalog | acknowledgement | NAME only | open |

### Match: start, report and result

| Command | Handler | Reply shape from | Evidence | Status |
|---|---|---|---|---|
| `CMD_ADD_FOUL` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_ADD_SCORE` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_ADD_SELECTING_PLAYER_NUM` | - | - | - | peer |
| `CMD_ALLREADY_FLAG` | - | - | - | peer |
| `CMD_BL_DATA_SYNC` | - | - | - | peer |
| `CMD_CHANGE_GAMEPHASE` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_CHANGE_PK_ORDER` | - | - | - | peer |
| `CMD_COMPLETE_MATCH_MENU` | - | - | - | peer |
| `CMD_COMPLETE_TEAM_SELECT` | - | - | - | peer |
| `CMD_DECIDE_TEAM_SELECT` | - | - | - | peer |
| `CMD_ENTRY_GAME` | rooms | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_GET_ENTRY_GAME` | rooms | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_GET_GAMERELAY` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_GAMERELAY_QUALITYCHECKLIST` | features | 2018 | fields READ, list empty (SEAM) | served |
| `CMD_LEAVE_GAME` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_READY_FLAG` | - | - | - | peer |
| `CMD_RESULT_SELECTING_PLAYER_NUM` | - | - | - | peer |
| `CMD_RESULT_SIDE` | - | - | - | peer |
| `CMD_SELECT_SIDE` | - | - | - | peer |
| `CMD_SEND_ABNORMALEND` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_SEND_GIVEUP` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_SEND_P2PFAILED` | catalog | acknowledgement | NAME only | open |
| `CMD_SEND_P2PSTATUS` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_FORFEITEDGAMEEND` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_SET_GAMEENV` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_SET_GAMEMEMBER` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_SET_GAMEMEMBERENV` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_SET_GAMEPLAYER_PLAYTIME` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_SET_GAMERELAY_CHECK_RES` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_SET_GAMERELAY_ERROR` | schema | acknowledgement | fields READ (result only) | ack |
| `CMD_SET_GAMERELAY_QUALITY` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_SET_GAMESIDE` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_GAMETEAM` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_SET_INJURYGAMEEND` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_SET_TEAMDATALOADED` | catalog | acknowledgement | NAME only | open |
| `CMD_SUB_SELECTING_PLAYER_NUM` | - | - | - | peer |
| `CMD_SYNC_MATCHPLAN_DATA` | - | - | - | peer |
| `CMD_TEAM_DATA_SYNC` | - | - | - | peer |
| `CMD_UPDATE_MATCH_MENU` | - | - | - | peer |
| `CMD_UPDATE_TEAM_SELECT` | - | - | - | peer |
| `CMD_USER_DATA_SYNC` | - | - | - | peer |
| `CMD_WATCH_ABNORMALEND` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_DECIDE_GAMEENV` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_ENTRY_GAME` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_FORFEITEDGAMEEND` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_GAMEADDPOINT` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_GAMERELAY_CHECK_RES` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_GIVEUP` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_INJURYGAMEEND` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_OWNGOALGAMEEND` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_SERVERMATCHEND` | World push | 2017 | fields READ, rendered, nothing sends it (SEAM) | open |

### Rankings and records

| Command | Handler | Reply shape from | Evidence | Status |
|---|---|---|---|---|
| `CMD_GET_BEGINNERRATING` | world / ml | Ranking Match (`rating_type` NONE): the World's ranked matches; other types: Master League, list empty (SEAM) | fields READ, values CHOSEN | served |
| `CMD_GET_GAMEADDPOINT` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_GAMERESULTS` | world | 2013 | fields READ, values INFERRED | world |
| `CMD_GET_GAME_TEAM_LIST` | menu2021 | 2017/2021 | fields READ, values INFERRED | served |
| `CMD_GET_MATCHREJECTLIST` | social | 2017/2021 | fields READ, values INFERRED | world |
| `CMD_GET_RANKING` | - | - | - | http |
| `CMD_GET_RANKING_BYID` | schema | acknowledgement | NAME only | open |
| `CMD_GET_RANKING_BYID_CLIENT` | - | - | - | http |
| `CMD_GET_WEEKLYRANKINGDATELIST` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_MATCHREJECTPID` | social | 2013 | fields READ, values INFERRED | world |

### Competition Online

| Command | Handler | Reply shape from | Evidence | Status |
|---|---|---|---|---|
| `CMD_ADD_COMPLG_RESULTS` | catalog | acknowledgement | NAME only | open |
| `CMD_GAIN_COMPLG_SPIKE` | schema | acknowledgement | NAME only | open |
| `CMD_GET_COMPLG_ASSISTRANKING` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_COMPLG_COMMENDATION_DATA` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_COMPLG_GOALRANKING` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_COMPLG_INFO` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_COMPLG_KIND_LIST` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_COMPLG_LIST` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_COMPLG_MATCH_START_TIME` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_COMPLG_MYENTRY_COMPEID` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_COMPLG_MYRESULTS` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_COMPLG_PLAYOFF_MATCH` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_COMPLG_PLAYOFF_MATCH_NTL` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_COMPLG_PLAYOFF_PLAY_OK` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_GET_COMPLG_PLAYOFF_RESULTS` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_COMPLG_PRE_RESULTS` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_COMPLG_TEAMRANKING` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_COMPLG_TEAM_DATA` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_COMPLG_TOURNAMENT` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_GET_NICKNAME_COMPE` | catalog | acknowledgement | NAME only | open |
| `CMD_JOIN_COMPLG` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_JOIN_COMPLG_MODE` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_LEAVE_COMPLG` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_LEAVE_COMPLG_MODE` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_QUIT_COMPLG` | catalog | acknowledgement | NAME only | open |
| `CMD_REQWATCHL_COMPLG_MATCHLIST` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_REQWATCH_COMPLG_PLAYERNUM` | competition-entry | 2017 | fields READ, values INFERRED | served |
| `CMD_SET_COMPLG_TEAM` | catalog | acknowledgement | fields READ (result only) | ack |
| `CMD_WATCH_COMPLG_ABORT` | - | - | - | peer |
| `CMD_WATCH_COMPLG_END` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_COMPLG_END_MATCH` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_COMPLG_END_PRE` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_COMPLG_MATCH_START` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |
| `CMD_WATCH_COMPLG_MATCH_START_TIME` | World push | PES 2013 / 2017 form | fields READ, values INFERRED | world |

### Master League Online

| Command | Handler | Reply shape from | Evidence | Status |
|---|---|---|---|---|
| `CMD_ACK_ML_MARKET_PRICE` | catalog | acknowledgement | NAME only | open |
| `CMD_ADD_ML_EVENT_COMPE_TEST` | catalog | acknowledgement | NAME only | open |
| `CMD_ADD_ML_MARKET_CHECKLIST` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_BUY_ML_MARKET_GAMEPLAYER` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_CHANGE_ML_LEAGUE` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_CHECK_ML_NEW_SPIKE` | schema | acknowledgement | NAME only | open |
| `CMD_CREATE_ML_MYTEAM` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_DECIDE_ML_MYTEAM_PLAYER` | catalog | acknowledgement | NAME only | open |
| `CMD_DELETE_ML_MARKET_CHECKLIST` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_DELETE_ML_MYTEAM` | catalog | acknowledgement | NAME only | open |
| `CMD_EXTEND_ML_MARKET_GAMEPLAYER` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_ACHIEVEMENT` | ml | Master League | fields READ, list empty (SEAM) | served |
| `CMD_GET_ML_CAPACITY_BONUS_LIST` | ml | Master League | fields READ, list empty (SEAM) | served |
| `CMD_GET_ML_COMPE_GAMEPLAYERLIST` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_DIVISION` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_DIVISIONRANKING` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_DIVISIONRANKING_BYID` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_DIVISIONUPDATE` | account | 2017/2021 | name only, INFERRED | served |
| `CMD_GET_ML_EVENTLIST` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_FILL_CAPACITY` | ml | Master League | fields READ, list empty (SEAM) | served |
| `CMD_GET_ML_GAMEPLAN` | settings | 2013 | fields READ, values INFERRED | served |
| `CMD_GET_ML_GAMERESULTS` | ml | Master League | fields READ, list empty (SEAM) | served |
| `CMD_GET_ML_GIFT_PLAYER_LIST` | schema | acknowledgement | NAME only | open |
| `CMD_GET_ML_ITEM` | schema | acknowledgement | NAME only | open |
| `CMD_GET_ML_ITEM_LIST` | schema | acknowledgement | NAME only | open |
| `CMD_GET_ML_LEAGUE_LIST` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_GET_ML_LEAGUE_STATS` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_GET_ML_MARKET_CHECKLIST` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_GET_ML_MARKET_ENV` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_MARKET_GAINRANKING` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_MARKET_GAMEPLAYERHISTORY` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_MARKET_POPULARRANKING` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_MARKET_PRICERANKING` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_MATCHEXPENSE` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_MATCHRECORD` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_GET_ML_MATCH_RESULT` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_GET_ML_MYTEAM` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_GET_ML_MYTEAM_EVENTLIST` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_MYTEAM_GAMEPLAYERLIST` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_GET_ML_MYTEAM_GAMEPLAYERLIST_OLD` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_MYTEAM_HISTORY` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_MYTEAM_PLAYER_RATING` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_NEWS_LIST` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_GET_ML_PLAYERPARAMSIZE` | - | - | - | http |
| `CMD_GET_ML_RANKING` | - | - | - | http |
| `CMD_GET_ML_RANKING_BYID` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_RANKING_BYID_CLIENT` | - | - | - | http |
| `CMD_GET_ML_RANKING_PLAYER` | - | - | - | http |
| `CMD_GET_ML_REGULAREVENTLIST` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_RIVAL_RANK` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_RIVAL_RANK_BONUS` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_RIVAL_RANK_LAST` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_RIVAL_RANK_STATUS` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_SEARCH_PLAYER` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_GET_ML_SHOP_ITEM_LIST` | schema | acknowledgement | NAME only | open |
| `CMD_GET_ML_SPIKE` | schema | acknowledgement | NAME only | open |
| `CMD_GET_ML_TEAM_TYPE_REVISION` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_TRADEHISTORY` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_TRADE_PLAYER` | catalog | acknowledgement | NAME only | open |
| `CMD_GET_ML_USER_INFO` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_GIFT_ML_MYTEAM_PLAYER` | schema | acknowledgement | NAME only | open |
| `CMD_JOIN_ML_MODE` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_LEAVE_ML_MODE` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_REQWATCH_ML_MARKET_PRICE` | catalog | acknowledgement | NAME only | open |
| `CMD_RESET_ML_MYTEAM` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_SEARCH_ML` | catalog | acknowledgement | NAME only | open |
| `CMD_SEARCH_ML_ALL` | catalog | acknowledgement | NAME only | open |
| `CMD_SEARCH_ML_NATIONAL` | catalog | acknowledgement | NAME only | open |
| `CMD_SELL_ML_MARKET_GAMEPLAYER` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_SEND_ML_GAMEPLAYERS` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_SET_ML_GAMEPLAN` | settings | 2013 | fields READ, values INFERRED | served |
| `CMD_SET_ML_ITEM` | schema | acknowledgement | NAME only | open |
| `CMD_SET_ML_MYTEAM_BASE` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_SET_ML_MYTEAM_NAME` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_SET_ML_MYTEAM_PLAYER_RATING` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_SET_ML_MYTEAM_TYPE` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_ML_MYTEAM_UNIFORMNUMBER` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_SET_ML_NEWS_COMMENT` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_ML_NEWS_COMMENT_BUY` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_ML_NEWS_COMMENT_COMPE_CHAMP` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_SET_ML_NEWS_COMMENT_NEW_LEAGUE` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_SET_ML_NEWS_COMMENT_RIVAL_RANK_CHAMP` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_ML_NEWS_COMMENT_SELL` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_ML_NEWS_COMMENT_TEAM_CREATE` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_SET_ML_NEWS_COMMENT_TEAM_RESET` | catalog | acknowledgement | NAME only | open |
| `CMD_SET_ML_NEWS_COMMENT_UNLOCK_LEAGUE_RECORD` | ml | Master League | fields READ, values CHOSEN | served |
| `CMD_SET_ML_SPIKE` | schema | acknowledgement | NAME only | open |
| `CMD_USE_ML_ITEM` | schema | acknowledgement | NAME only | open |


Open in this table, by what it needs:

- The 19 open names with a decoder are pushes the World renders (`CMD_WATCH_*`) and the
  block watches `CMD_REQWATCH_BLOCK` and `CMD_REQWATCHL_BLOCK_MATCH_LIST`; a bare request
  to them is not what the client sends, so the report shows them acknowledged.
- Master League Online: every command with a decoder is answered from the stored team;
  the 96 names with no codec class are never sent by this client. Left empty (SEAM): the
  achievements, the capacity fill and bonus lists, the transfer notices, the beginner and
  position ratings and the match history. The Sign Player list (`ML_MARKET_PLAYER_PARAM`)
  is served from the install's player table with per-player costs (see "Sign Player" and
  "Costs, capacity and the market screens" below).
- Competition Online: entries, list and counts come from the 2017 handlers; with no
  scheduled competition the list is empty. The result and ranking commands have no
  data.
- The login: whether `username` is a Steam id as in 2017 and what `hash` and
  `platform` carry are INFERRED from the sibling.

## Master League Online decoders (READ, 2026-10-23)

The reply decoders of the generated codecs look each key up in the reply
document, test its type (`isSTR`: tag 6; `isNUM`: tags 1 to 5 and 7; `isARR`:
tags 0 and 8) and only then read it, so a number sent where the decoder tests
for text, or the reverse, is not read. The fields below are the decoders'
own, with their type and nesting, read with a per-function listing of the key
pushes and the helper calls after each
(`CmdGetMlMyteamResult` at 0x1698b20, `CmdGetMlUserInfoResult` at 0x1696620,
`CmdGetMlLeagueListResult` at 0x16a1f90, `CmdGetMlLeagueStatsResult` at 0x16ac130,
`CmdGetMlMatchResultResult` at 0x1622430, `CmdGetMlMyteamGameplayerlistResult` at
0x169a020, `CmdGetMlMarketChecklistResult` at 0x16a05b0, `CmdGetMlMatchrecordResult` at
0x16215a0, `CmdGetMlNewsListResult` at 0x1623870, `CmdBuyMlMarketGameplayerResult` at
0x16aabd0, `CmdSellMlMarketGameplayerResult` at 0x16ab520; the others in
`pes2014_ml.rs`'s module note). `t` is text, `n` a number, `[]` a list of records.

| Command | Reply |
|---|---|
| `CMD_GET_ML_MYTEAM` | `myteam{ n team_resource, t team_name, t team_name_short, n base_team_id, n purchase_count, t team_type, t team_status, n total_price_old, n team_power, n capacity, t team_title, n team_title_number, t entry_league, entry_league_data{ t league, n entry_capacity, n limit_capacity, n entry_user_num }, t is_license, t team_power_lv }` |
| `CMD_GET_ML_USER_INFO` | `t entry_league, n total_capacity, t capacity_lv, [team_power_lv_border_list: t team_power_lv, n border_min, n border_max], n enable_buy_num` |
| `CMD_GET_ML_LEAGUE_LIST` | `[league_data_list: t league, n entry_capacity, n limit_capacity, n entry_user_num]` |
| `CMD_GET_ML_LEAGUE_STATS` | `[stats_list: t rating_type, t league, n game_count, n rating, n rating_max, n rating_min, t skill_level, n win, n draw, n lose, n win_s, n win_s_max, n goals_scored, n goals_conceded, n rank]` |
| `CMD_GET_ML_MATCH_RESULT` | `n get_capacity, n total_capacity, n enable_buy_num, n purchase_count, [capacity_bonus_list: t bonus_kind, n bonus_rate], stats{ the league stats entry }` |
| `CMD_GET_ML_MYTEAM_GAMEPLAYERLIST` | `n player_list_num, [player_list: n gameplayer_id, n market_price, n market_price_old, n buy_price, t market_price_move, t is_trade_stop, n trade_stop_date, n before_games, n games, n goal, n assist, injury{ n part, n symptom, n level, n level_no_self_conscious, n mcount_left }, t position, n overall, n owner_num, n market_price_max, n market_price_min, n uniform_number, n trade_stop_term, n tiredness, n contract_term, contract_price_list[n], n now_yellow_card_count, n now_red_card_count, t ml_condition, n gameplayer_cost, n rating, n amount], n active_user_num, t league` |
| `CMD_GET_ML_MARKET_CHECKLIST` | `n gameplayer_list_num, [gameplayer_list: n gameplayer_id, n market_price, n market_price_old, n market_price_max, n market_price_min, t market_price_move, t is_trade_stop, n trade_stop_date, n trade_stop_term, n owner_num, t position, n overall, t mkt_pname, n contract_price, n gameplayer_cost]` |
| `CMD_GET_ML_MATCHRECORD` | `match_record{ n win_num, n lose_num, n draw_num }`, the same for `quick_record` and `compe_record`, `n consecutive_win, n consecutive_win_record, n avr_get_goal, n avr_loss_goal` |
| `CMD_GET_ML_NEWS_LIST` | `n news_list_num, [news_list: t news_type, t text, t comment, n xuid, n pid, t news_kind, n id, t name]` |
| `CMD_BUY_ML_MARKET_GAMEPLAYER` | `n enable_buy_num, n capacity` |
| `CMD_SELL_ML_MARKET_GAMEPLAYER` | `n capacity` |
| `CMD_GET_ML_CAPACITY_BONUS_LIST` | `n capacity_win, n capacity_draw, n capacity_lose, [capacity_bonus_list: t bonus_kind, n bonus_rate]` |
| `CMD_GET_ML_FILL_CAPACITY` | `[fill_capacity_list: n capacity, t reason]` |
| `CMD_GET_ML_ACHIEVEMENT` | `[league_achievement_list: t league, achievement_list[]]` |
| `CMD_GET_ML_SEARCH_PLAYER` | `n player_list_num, [player_list: n gameplayer_id, n market_price, t is_trade_stop, n trade_stop_date, n trade_stop_term]` |
| `CMD_GET_ML_GAMERESULTS` | `n game_res_num, [game_res_list: 30 fields of a match result]` |
| `CMD_CHANGE_ML_LEAGUE`, `CMD_CREATE_ML_MYTEAM` and the other writers | `result` alone |

Enumerations (the client's tables, READ): league `LEAGUE_PREMIERE`, `LEAGUE_A`, `LEAGUE_B`,
`LEAGUE_C`, `LEAGUE_NONE` and a `_COACH` form of each but none; team power level
`TEAM_POWER_ANY`, `TEAM_POWER_LV1` to `TEAM_POWER_LV5`, `TEAM_POWER_NONE`; capacity
level `CAPACITY_LV1` to `CAPACITY_LV5`; skill level `BEGINNER` to `SUPERSTAR`; team type
`BALANCE`, `PHYSICAL`, `SPEED`, `TECHNIQUE`, `SETPLAY`, `TEAMWORK`; team status `CREATED`,
`NOCREATE`; news kinds `COMMENT_NEWS_TEAM_CREATE`, `COMMENT_NEWS_JOIN_LEAGUE`,
`COMMENT_NEWS_UNLOCK_LEAGUE_ENTRY`, `COMMENT_NEWS_UNLOCK_COMPE_CHAMP` and the other
`COMMENT_NEWS_UNLOCK_*`; statistics type `ML_MATCH`, `ML_MATCH_COACH`, `ML_RANK_MATCH`,
`ML_RANK_MATCH_COACH`, `ML_COMPE_MATCH_COACH`; capacity bonus `CAPACITY_S/M/L`, `RATING_S/M/L`.

What differs from PES 2013's Master League: the team and the market replies carry a
`capacity` (`capacity`, `total_capacity`; no decoder of them reads `team_funds`, which only
the player card does), a team enters a league
(`LEAGUE_*`, `CMD_CHANGE_ML_LEAGUE`, per-league statistics), the team record
carries `team_power_lv` and `capacity` and drops `ml_skill_level`, `point` and
`enable_buy_num` (the last moved to `CMD_GET_ML_USER_INFO` and the buy reply), and the
squad entries add `rating`, `before_games`, `amount` and `gameplayer_cost`. What
is the same: the squad, checklist, buy, sell, uniform number and rating writers,
the news list and the match record keep PES 2013's fields, so they run through the
same handler.

How it is served (`pes2014_ml.rs`, in the chain beside myClub): a club is PES 2013's record
(`pes2013_ml::Club`) under the keys `pes2021.pes2014.ml.club` and `.news`, and the league
and licence flag under `pes2021.pes2014.ml.state`; all three start with the prefix that
brings a record back under the unsigned player id after a restart. The player is the
connection's admitted login, never the request's `pid`. A Master League match rides the
room path and is booked once, when the client's `CMD_SEND_ML_GAMEPLAYERS` and the
World's match result have both arrived, in either order (OBSERVED for 2013, INFERRED
for 2014). Evidence grades are in the module note: field names, types and enumerations
READ; values and the capacity model CHOSEN; which statistics type and which news kind a
list entry carries INFERRED from names.

## HTTP rankings and URL kinds (READ, 2026-10-23)

The kind each HTTP command fetches is the default `urltype` of its request class:

| Command | Kind | Served at |
|---|---|---|
| `CMD_GET_RANKING` | `RANK` | `/pes2014/rank` |
| `CMD_GET_RANKING_BYID_CLIENT` | `RANK_BYID` | `/pes2014/rank_byid` |
| `CMD_GET_ML_RANKING` | `ML_RANKING` | `/pes2014/ml/ranking` |
| `CMD_GET_ML_RANKING_BYID_CLIENT` | `ML_RANKING_BYID` | `/pes2014/ml/ranking_byid` |
| `CMD_GET_ML_RANKING_PLAYER` | `ML_RANKING_PLAYER` | `/pes2014/ml/ranking_player` |
| `CMD_GET_ML_PLAYERPARAMSIZE` | `ML_MARKET_PLAYER_PARAM_SIZE` | `/pes2014/ml/playerparamsize` |
| `CMD_GET_AVATAR_HTTP` | `AVATAR` | `/pes2014/avatar` |
| `CMD_GET_DLC_FILELIST` | `FLOW` | `/pes2014/flow` |

The reply decoders are the same JSON document readers as above. INFERRED: the request is
the command's `sends` fields posted as a form, as PES 2017's is; the asset service routes
by path, so it does not depend on that. Replies:
`RANK` and `RANK_BYID`: `result, n date, n total_rank_num, [rank_list: n pid, t name, n xuid,
n rank, match_record{ n win_count, n draw_count, n lose_count, n win_s_max, n rating }]`
(`npid` is a console record and is left out); `ML_RANKING` and `ML_RANKING_BYID`: `result, n date,
n rank_list_num, n total_rank_num, [rank_list: n pid, n xuid, n rank, t team_name, n base_team_id,
t name, t ml_skill_level, n ml_rating, n con_win, match_rec{ n win_num, n lose_num, n draw_num }]`;
`ML_RANKING_PLAYER`: `n date, n rank_list_num, [rank_list: n gameplayer_id, n rank, n owner_num]`;
`ML_MARKET_PLAYER_PARAM_SIZE`: `n file_size, n uncompressed_file_size`; `AVATAR`: `n avatar_data_size,
t avatar_data, t avatar_md5`; `FLOW`: `n dlcfile_list_count, [dlcfile_list: t name, n size, t url,
t sha256, t dlc_version]`.

`gateinfo::pes2014_urls` hands these out in place of PES 2013's `RANK` and `ML_RANKING`
(text documents its JSON decoders cannot read); every other kind of PES 2013's list stays
(the client's kind table holds the same names). The asset service answers `/pes2014/` paths
as JSON (`AssetService::pes2014`); the player board comes from the World's standings of
PES 2014 players, the Master League boards from the stored clubs (`pes2014_http.rs`).
The size reply is `file_size` and `uncompressed_file_size` of the player parameter file below
when `[pes2014] game_dir` names an install, and 0 and 0 without it (a list of ids the
client's own table lacks would show blank rows). OBSERVED, one client, with 0 and 0: Sign
Player > Advanced Search listed the club's own 28 players.

## Sign Player: the player parameter file (READ and OBSERVED, 2026-10-30)

READ from the client's image (a dump of the running process, Ghidra decompiles): the Sign
Player scene runs a script process named `Online/MLO/Command/CmdGetMlPlayerParamSize`
(class `onlinemode::TaskReadMlPlayerList`, state machine at `0x182ce00`, buffer getter
`0x182cd00`), which is not the PES 2012 and PES 2013 reader.

1. State 0 creates the command object `CommandObjectCmdGetMlPlayerParamSize` (vtable
   `0x1be1c7c`), an HTTP command: url kind `ML_MARKET_PLAYER_PARAM_SIZE` (enumerator 0x1d in
   the kind table at `0x19e5e38`, pushed as `push imm; call` per name). The reply handler
   (`0xa91b00`, reply decoder `0x16a68b0`) reads `file_size` (object +0x144) and
   `uncompressed_file_size` (+0x148) as numbers.
2. State 2 multiplies each by 2.0 (constant at `0x1ab8568`), ends the task in error when
   either result is 0, allocates a download buffer and an output buffer of those sizes and
   downloads the url named `ML_MARKET_PLAYER_PARAM` (enumerator 0x1c) into the first.
3. State 3 waits for the download, then always calls zlib `uncompress` (`0x185e120`: inflateInit,
   inflate with `Z_FINISH`, inflateEnd) from the received byte count into the output buffer.
   There is no "sizes equal, use the body as text" branch (PES 2012 and PES 2013 have one),
   so the body is always a zlib stream and the output buffer must hold the text.
4. The consumer (`0xb8a460`, one of the Master League process steps) copies the inflated
   text into a NUL-terminated string and builds the list (`0xa35a90`): the text is split at
   `\n` and each line at `,` (`0xa3a430`, which also reads quoted fields), and every line
   must have six fields because the rows are read at a stride of six strings. Each field is
   read with `>>` into an unsigned number. Field 0 is the player id; one of fields 1 to 4
   is kept beside it (field 2, 3 or 4 when the club's league number is 0, 1 or 2, field 1
   otherwise); field 5 is read and dropped. An empty line ends the text. The list entry is
   0x88 bytes, the id first and the kept number at +0x80. Names, ratings, positions and
   clubs come from the client's own player table by id.

The format has nothing to do with `Player.bin`, so no slice of the install is served. The
server writes `id,P,P,P,P,P` for every player id the install's `PlayerAssignment.bin` names
(9,905 lines, 406,377 bytes before compression), `P` being the player's cost (below).

Which column is kept (READ and OBSERVED, 2026-10-30): the loop at `0xa35a90` takes the club's
league index from the Master League context (`+0x1d4`) and keeps field 2, 3 or 4 for index 0, 1
or 2 and field 1 for any other. A run with the columns written as P+1 to P+5 showed P+2 for a
club in `LEAGUE_A` (the client's Association League), P+3 after Change League to `LEAGUE_B`
(Lega Catenaccio), P+4 in `LEAGUE_C` (Continental League) and P+1 in `LEAGUE_PREMIERE`
(Galactico League). The client's own text says why there is one column per league: the Change
League dialog reads "All leagues are subject to their own rules regarding player costs", and
the league descriptions say Association League lowers the cost of physical and quick players,
Lega Catenaccio of defensive players and Continental League of technical players and good
passers, and that every league but Galactico League has a wage cap (the total cost of the
squad). CHOSEN: this server runs one market, so the four columns hold the same number; the
per-league discounts are not derivable (see "Kinds of player in the league descriptions").

OBSERVED, one client, an existing club: Football Life > Master League Online > My Team > Sign
Player > Advanced Search fetched `/pes2014/ml/playerparamsize` and `/pes2014/ml/playerparam` and
showed "Search Results 9905"; Search listed the players by the client's own names, ratings and
positions. The first player opened Sign Player,
Sign, and the dialog showed Total Costs, "No. of players you can sign" and the team's strength
and abilities before and after; the client sent `CMD_BUY_ML_MARKET_GAMEPLAYER` and showed
"Signed ... You can now sign 9 player(s)."; Squad List and the panel's `/club` and
`/admin/clubs/<profile>` listed the new player.

## Costs, capacity and the market screens (READ and OBSERVED, 2026-10-30)

**What a cost is.** The kept column is the player's cost. The list entry (0x88 bytes) carries it
at `+0x80`; the search conditions' kind 10 reads that slot (`0xa28100` to `0xa281c0`, the
comparisons and the getter), the Sign dialog adds it to the club's "Total Costs" and the
squad and checklist replies carry the same quantity as `gameplayer_cost`. The Master League
context holds two numbers beside it: `+0xc` is `total_capacity` of `CMD_GET_ML_USER_INFO`
(the "Total Asset Points", shown as "Total Assets") and `+8` is `capacity`, what the squad
costs ("Total Costs"; the buy and sale replies set it, `0xa18980` and `0xa92d00`, and at login
it showed the `capacity` of `CMD_GET_ML_MYTEAM`). "Pts. Left" is the difference. A team whose costs exceed its assets gets "The total
cost of players in your team has exceeded your Total Asset Points" (OBSERVED when the sale reply
carried a larger number than the limit), and a signing past the limit is the buy command's
`ERR_OVER_COST_LIMIT`, which the client answers with "Unable to sign this player as your total
cost of players will exceed the league-wide wage cap" (OBSERVED).

**The model this server uses (CHOSEN, numbers; READ, semantics).** `total_capacity` is the
club's funds field (a new club starts at 500000, a match pays into it, a signing does not touch
it); `capacity` is derived, the sum of the cost of every squad player. A signing past the limit
is `ERR_OVER_COST_LIMIT`, a squad at 23 is `ERR_TEAM_MEMBER_FULL`. Before this change the
server sent the funds as `capacity` and a flat 100000 as every cost: a sale then raised the
"Total Costs" past the limit and the client refused it, and the total could not fall.

**The rating.** The client has no formula from rating to cost (the cost is the server's), but it
rates every player for its lists: the number beside a name is the function at `0xc2e4c0`, called
with the registered position and mode 2, over the in-memory record that `0xc164b0` fills from
the 184-byte `Player.bin` record. READ: a 6-bit ability field plus 0x28 for the abilities (ids
15 to 35), the position as the low nibble of `+0x24`, the table at `0x1c5e5b0` (126 rows of
position, ability id and weight, summed in single precision with 25 taken off an ability of 25
or more), truncation after adding 0.5, a bonus of 7, 8 or 9 for the registered position and a
clamp to 40 through 109. `pes_gamedata::pes2014::overall` carries it. OBSERVED: 26 players of
the Sign Player and squad lists, registered positions 0 to 8, 11 and 12, printed the number the
port gives (for example Xavi 97, Casillas 95, Duff 84, the default squad 65 to 77); positions 9
and 10 and the adaptation bonuses for another position are READ and not seen. The install's
ratings run from 49 to 100 with a mean of 76.5 (10,366 assigned players).

**The cost curve (CHOSEN).** `crate::pes2014_ratings`: 25000 for a player rated 80, doubling per
8 points and halving below, in steps of 500, at least 1000. The curve is fitted to the client's
Recommended Player Search, which keeps players whose cost lies between a twentieth and a
sixteenth of `total_capacity` and not above what is left: with 500000 that is 25000 to 31250,
ratings 80 to 82. The default squad (rated 62 to 77) costs 306500, 61 percent of the starting
limit, and a 100-rated player costs 141000.

| Screen | Command | Read and seen |
|---|---|---|
| Advanced Search | none (the list is filtered on the client) | the list file; the kept column per league above |
| Recommended Player Search | none | READ: `0xa35430` builds four conditions on the list (cost at least `+0xc / 20`, at most `+0xc >> 4`, at most `+0xc - +8`, and a sort), then keeps at most three players per position. OBSERVED: with the flat 100000 it said "No players meet the search conditions"; with the curve it listed 39 players rated 80 to 82 at 25000 to 29500, "Pts. Left 174500" |
| Favourite Players | `CMD_GET_ML_MARKET_CHECKLIST`, `CMD_ADD_ML_MARKET_CHECKLIST`, `CMD_DELETE_ML_MARKET_CHECKLIST` | READ: the list entry's cost slot is the entry's `gameplayer_cost` (record dword 0x26), not `market_price`, so a checklist reply without it showed every cost as 0 (OBSERVED). Add, the list with its costs (32500 for a rating of 83) and Remove from Favourites worked |
| Release Player (sale) | `CMD_SELL_ML_MARKET_GAMEPLAYER` | READ: `n capacity` is the squad's cost afterwards. OBSERVED: Total Costs 306500 to 297500 and "IVYGHASEK released." (before: the exceeded-assets refusal above) |
| Sign Player (buy) | `CMD_BUY_ML_MARKET_GAMEPLAYER` | `n enable_buy_num, n capacity` (the squad's cost afterwards). OBSERVED: 25000 added to 320500, "Signed A. PALOP. You can now sign 8 player(s)." |

`CMD_GET_ML_SEARCH_PLAYER` is not sent by any of these screens: Advanced Search filters the
downloaded list on the client (the list builder runs, then the process takes its `search`
transition) and Recommended Player Search is the local filter above.

**The squad size (READ and OBSERVED, 2026-10-30).** The 23 in the client's refusal text is a
literal in its text file, and the limit is the server's. READ: the buy command's (command, error)
table (`0x1bf84d0` onward, searched by `0xac27f0`, which compares the command and the error name and
returns a message id) maps `ERR_TEAM_MEMBER_FULL` to message `0x20f007a`, "The maximum squad size
permitted in "My Team" is 23. Therefore, you are unable to add any more players."; the Master League
Online rules page says "A team must have a minimum squad size of 16. On the other hand, maximum squad
size is restricted to 23.", and the offline Master League's text says 32 (the figure this server used
before, taken from what the Squad List could draw). No client code was found that compares a count
against 23: OBSERVED, a club of 31 players got the Sign dialog ("Nos. of My Team players 31 to 32"),
and Sign sent `CMD_BUY_ML_MARKET_GAMEPLAYER`, and only the server's `ERR_TEAM_MEMBER_FULL` produced the
dialog. The rules page also says every user starts with
an identical squad. So the server refuses a signing at 23 players (`SQUAD_MAX_2014`), a sale below
16 is `ERR_TEAM_MEMBER_LACK` (the sell command's own error), and a new club starts with the default
squad's players of shirts 1 to 23 (CHOSEN; the default squad has 28, shirts 24 to 28 dropped). A club
made before this keeps its players and signs again once released down to 22. The 33 and 34 player
blank Squad List (OBSERVED earlier: the client spins) can no longer come from a signing.

**Change League (READ and OBSERVED, 2026-10-30).** READ: the scene `OnlineMlLeagueSelect`
(`0x90a970`; the four leagues are the table at `0x1b6a3c8`, 0x10 bytes each) chooses between three
paths by what the client holds. The league the team is in: the dialog "You already play in %s"
(`0x2260084`). A league whose achievement count at the client is zero, named `DialogFirstParticipation`
(`0xa188c0` counts the non-zero bytes of the league's 15 achievement bytes, `0x958630` is the caller):
"You will move to %s with your current lineup" (`0x2260082`) and the save-and-load note (`0x226007f`),
then `CMD_CREATE_ML_MYTEAM`. Any other league, named `DialogLeagueParticipated`: "Move to %s and load
your My Team data from %s" (`0x226007e`), then `CMD_CHANGE_ML_LEAGUE`. Galactico League (index 3) when the
Total Assets are below its entry points: "Your current Total Assets stand at %d points. To play in %s, your points total must be
%d or more" (`0x2260083`). Both dialogs say the team of the league being left is saved on the server
with its lineup as it stands and loaded in that state on a return, and `CMD_GET_ML_MYTEAM`,
`CMD_GET_ML_MYTEAM_GAMEPLAYERLIST`, `CMD_GET_ML_GAMEPLAN` and `CMD_SET_ML_GAMEPLAN` carry `league`.
Total Assets belong to the player ("Total Assets unlike money does not increase or decrease every time
you sign or release a player", "To play in %s your points total must be %d or more"), so the funds
field stays global.

OBSERVED, one client, a club created before the change (31 players, `LEAGUE_PREMIERE`): Change League
to Association League showed the first participation text and sent `CMD_CREATE_ML_MYTEAM` with
`league` `LEAGUE_A`, `team_name` and `team_name_short` of the club, `base_team_id`, `is_license`,
`check_team_name` `YES` and `default_member` `LEAGUE_PREMIERE` (the league whose team supplies the
members; not the YES the first creation of the test client sends). The home screen then read
Association League and the Squad List 1/31; one player (Stramberg) was released there (Total Costs
407000 to 394500, "STRAMBERG released."). Change League back to Galactico League showed the
participated text ("Move to Galactico League and load your My Team data from Galactico League") and
sent `CMD_CHANGE_ML_LEAGUE` `league` `LEAGUE_PREMIERE`, and the home read Galactico League, Total Costs
407000 and a Squad List 1/31 with Stramberg: the first league's team was intact
. INFERRED: the client marks a league as participated after
entering it in the session (the achievement lists this server sends are empty, SEAM), so a return in
the same session is a change and one after a restart is a create.

The server keeps a team per league (`pes2014_ml.rs`, module note). The active league's team stays
under the club key; the team of a league left is stored under `<club key>.<LEAGUE>` and persisted with
it. A create or a change into a league the player has no team in starts with the current lineup,
name, style and an empty record; into one it has been in, the stored team comes back as it was left.
A create for a player who already has a team is a move, never a restart (`CMD_RESET_ML_MYTEAM`
restarts). Kept across leagues (CHOSEN): funds, the weekly signing tally, history, trades, favourites.
`CMD_GET_ML_LEAGUE_STATS` answers the stored team's record for a league the player left and one entry
with no games for a league it has no team in; it must answer a `LEAGUE_NONE` request (the club home
sends it) with the active team's record: an empty list left the client on a blank stadium
(OBSERVED). OPEN: the achievement lists are empty, so after a restart the dialog of a return reads
"with your current lineup" while the server loads the stored team; the ranking boards, the pairing and
the panel's /club read the active league's team only; the `league` of `CMD_GET_ML_MYTEAM_GAMEPLAYERLIST`
and the game plan commands is read as the active league's (OBSERVED: `CMD_GET_ML_GAMEPLAN` asked for the active league).

**Kinds of player in the league descriptions (READ, 2026-10-30).** The client has no classification of
players into physical, quick, defensive, technical or passers: the league texts (Association League
"sign physical and quick players at a lower cost", Lega Catenaccio "defensive players", Continental
League "technical players and good passers of the ball") are descriptions only, the cost of each
player reaches the client in the parameter file's four columns and in `gameplayer_cost`, and the
player search's conditions (Player Name, Club Teams, Nationality, Position, Height, Age, Overall
Rating, Player Costs, Combined Ability, Ability, Playing Styles) name no kind. "Combined Ability" is
"a simplified numerical value which represents the player's performance level", that is the rating.
Nothing in the client or in `Player.bin` says which abilities Konami counted, so the per-league
columns stay equal (CHOSEN); a classification by ability groups (speed and acceleration, physical
contact and stamina, defensive prowess and ball winning, ball control and dribbling, the two pass
abilities) would be a CHOSEN rule that nothing could grade.

## With the menu flags set: login to a created room (OBSERVED, 2026-10-23)

Every step below is with the five menu flags set to 1 through the debugger
(a local client-run script); the client does not set them
itself in any state reached so far. One client, against `revoserver` built from
main, ports moved by the hook, a PES 2014 account created in the run.

- Ranking Match and Friendly Match Lobby both start with the controller
  assignment screen, then "Testing Network Environment": the client posts
  `GateInfo.php` (answered 501, which does not stop it), runs the NTL STUN
  tests against the UDP 3478 and 3479 pair (all answered, the client's own log
  shows the mapping, filtering and binding results) and tries UPnP.
- It then fetches the Konami Online User Agreement from `/eula/pes` on the
  asset port (`User-Agent: WinningEleven/14.0`, over plain HTTP; the
  NUL-terminated framing the other generations use). With no asset listener
  bound for this title the client connected to the asset port and showed
  "Unable to send or receive Data." instead; binding it fixed that
  (`crates/pes-server/src/main.rs`).
- Login screen: Login ID, KONAMI ID Password, Registration Code, One Time
  Password. OK posts the Konami ID authentication over HTTP (`konami_id`,
  `passwd` of 32 characters, `type`, `remote_addr`), then `CMD_GET_CHALLENGECODE`
  and `CMD_LOGIN` with `another` NO, `check_heartbeat` YES, `dlc_version` 0.00,
  `has_onlinepass` YES, `hash` (base64 of 16 bytes), `parabin` (`entry_hash`,
  `player_hash`), `patch_version` 1.00, `platform` PC, `registration_code`,
  `username` empty and `version` "PC  1.00". There is no Steam id, so the login
  identity was first the first eight bytes of `hash` (CHOSEN); see "Login
  identity across launches" below for why that was replaced. With the empty `username` taken as no identity the World
  refused `CMD_GET_LOBBYLIST` and the client showed "An unexpected problem has
  occurred while communicating with the PES2014 server." with no code.
- `CMD_GET_PLAYERLIST` with no player leads to "Create New User Data" and a User
  Name box; the name is accepted. Then `CMD_SEND_IPANDPORT_NTL`,
  `CMD_GET_GAME_TEAM_LIST`, `CMD_SET_MYPES`, `CMD_CHECK_CHEAT`,
  `CMD_GET_SERVER_ENV`, `CMD_GET_MANNER_WARN`, `CMD_GET_GLOBALINFOTITLELIST` and
  `CMD_GET_PRIVATEINFOTITLELIST`, each answered NOERR.
- Friendly Match Lobby: `CMD_GET_LOBBYLIST` shows "Select server" with Lobby 1
  to 4 at 0/100; `CMD_JOIN_LOBBY` (`lobby_id` 1), `CMD_GET_LOBBYINFO` and
  `CMD_GET_BLOCKLIST` show "Select Lobby" with Block 1; `CMD_JOIN_BLOCK`
  (`block_id` 0) and `CMD_REQWATCHL_ROOMLIST` show the Match Room List with
  Create Match Room and Room Numbers 0; Create Match Room opens Match Room
  Settings (name, security, password) and General Match Settings (match time
  10 min by default), then `CMD_CREATEJOIN_ROOM` (`match_type` OC_FREE,
  `max_players` 2, `enable_guest` YES, `is_anyplayers` NO, `is_invite_limit`
  NO, `lang` EN, `vs_com` NO, `use_original_player` NO, `team_flag` three
  YES) puts the owner in the room: Start Match, Load User Data, Add Guest User,
  General Match Settings, Leave Match Room, with the owner as HOME and "Please
  wait until there are enough users to start a match". `CMD_SET_GAMEENV` follows
  with `game_env` (`ball_type` 65534, `condition`, `cpuLevel`, `exGame`,
  `gametime` 10MINUTES, `injury`, `limitTime`, `motivation`, `pkOnOff`,
  `substitution`). Leaving sends `CMD_LEAVE_ROOM` and returns to the room list.
- Ranking Match: `CMD_GET_QUICKMATCHOPTION` gives Quick Match Settings (Rating,
  Team Class Restrictions, Support Setting Level, Add Guest User); Go to
  Matchmaking sends `CMD_GET_MAINTENANCE_INFO`, `CMD_GET_GAME_TEAM_LIST`
  (`team_class` TEAM_A) and `CMD_START_MATCHING` (`matching_type` OC_RANK,
  `game_time` GT10, `class_type` TEAM_A, `rating_level` RATING_LEVEL_1,
  `pass_level` 1, `is_*` NO, `xsession_info` with `ina`, `ina_online` and
  `port_online` 0, `pid`). The reply carries `try_info` (`ping`, `try_count`,
  `ping_add`) and the client shows "Searching for an Opponent." It then sends
  nothing but heartbeats for 90 s; the cancel dialog's Yes sent no
  request in that run. READ: the cancel task is created only while the matching
  object's status (+0x10, 0xa3bcf0) is 1. With a `CMD_WATCH_MATCHING`
  `matching_state` `SEARCHING` push after the start reply (as PES 2018 needs),
  Cancel > Yes sends `CMD_CANCEL_MATCHING` (OBSERVED 2026-10-23), the server
  pushes `CANCEL`, and the client returns to Quick Match Settings.
- `CMD_SEND_HEARTBEAT` and `CMD_GET_SERVER_ENV` arrive with `svrtype`
  "NotImplement", which the service logs as an unknown type; they are
  answered.

## Two clients: a Friendly Match room to full time (OBSERVED, 2026-10-23)

With the menu flags set on both clients (the detaching variant of the poke
spec, so no debugger is attached during the match), each client in its own
prefix and pinned to its own six cores, Direct3D 9 through DXVK, against one
`revoserver` (HTTP and asset ports moved by the hook).

- The two clients log in with different Login IDs. `CMD_LOGIN`'s `platform` is
  `PC` and `username` is the typed Login ID or empty; `hash` differs per Login
  ID and is the same across logins of one ID, so the identity is taken from
  `hash` whatever `username` holds (a typed ID that happens to be hex was read
  as a platform id before, which left the second client unadmitted and its
  `CMD_GET_LOBBYLIST` refused).
- A creates the room (Match Time 5 min); B's Match Room List shows it only when
  the room's `gameenv.gametime` is text (`"5MINUTES"`, the form the client sends
  in `CMD_SET_GAMEENV` and its decoder tests with `isSTR`): with a number the
  room did not appear. Enter on the listed room then showed "Data Pack
  Incompatible." until the room carried `dlcontent` `0.00`, the client's own
  data pack; the client then sent `CMD_GET_IPANDPORT_NTL` and
  `CMD_REQWATCHL_ROOMPLAYERLIST_NTL` and showed the room with Match Format,
  Match Time 5 min and the HOME and AWAY seats.
- A's Start Match goes to team selection on both clients (60 s timer,
  `CMD_SET_GAMEMEMBER`, `CMD_SET_GAMETEAM` from each), then loading
  (`CMD_SET_GAMEMEMBERENV`, `CMD_CHANGE_GAMEPHASE` from each) and the match,
  with the same match clock on both clients.
- In the match the clients report `CMD_ADD_SCORE`, `CMD_ADD_FOUL`,
  `CMD_SET_GAMEPLAYER_PLAYTIME` and `CMD_CHANGE_GAMEPHASE`; both clients showed
  Galatasaray 0 - 1 Rosario Central at full time and the same Team Stats
 . The Results screen
  (Return to Match Room 0/2, 120 s timer) accepted no key or click and sent no
  request; at the end of the timer both sent `CMD_LEAVE_GAME` and returned to
  the room, which shows 1 match, A 0 wins and B 1 win
 .

## Flags written by the hook, no debugger (OBSERVED, 2026-10-23)

The hook's `[[memory_write]]` entry for the system object (pointer 0x2101e98,
offset 0x3c, five bytes of 1, image check at 0x851010 against the builder's
first bytes) logs "image check passed" and "wrote 5 bytes" at boot, before the
main menu is built, and both clients then offer Ranking Match, Friendly Match
Lobby and Team Play Lobby with no debugger attached. With the object read as
`0x4f758f8 + 0x3c` in both prefixes. Clients run this way started a Ranking
Match search and reached "Searching for an Opponent." as before.

## Ranking Match with two clients (OBSERVED, 2026-10-23)

Two clients (hook-written flags, each on its own cores, DXVK, no debugger),
Match > Ranking Match, Go to Matchmaking on each.

- `FINISH` as the first pairing push (PES 2021's value) left both clients on
  "Searching for an Opponent." with the opponent panel a spinner. READ (0xa838d0,
  the handler of `CMD_WATCH_MATCHING`): this client gives `SEARCHING` status 1
  and `FOUND` status 2 and loads `member[]` for both; `FINISH` only sets a flag.
  The quick-match task (0xa9b480, state 5) leaves its wait on status 2, so the
  pairing push carries `matching_state` `FOUND`. With it both clients showed
  both names and "Checking Connection Status." and sent
  `CMD_SEND_MATCHING_CHECK_RES` (`is_passed` YES, `vs_pid` the opponent).
- The clients then wait for a `FINISH` push; this server sends it as the
  answer to each client's own check (INFERRED: Konami's server sends it when
  both have passed). After it the clients sent `CMD_GET_GAMERELAY`,
  `CMD_SET_GAMEMEMBER`, `CMD_SEND_SYSTEM_NOTICE`, `CMD_SET_GAMEMEMBERENV`,
  showed the same team selection screen (a 25 s countdown) and, after
  `CMD_SET_GAMETEAM` from each, loaded the match
  (`CMD_CHANGE_GAMEPHASE` from each) and kicked off with the same match clock
  (, 18:23 on both). The match is 10 minutes.
- One goal was reported (`CMD_ADD_SCORE`). At 17:01:59 one client sent
  `CMD_SEND_ABNORMALEND` with reason `SYNC_FAILED` and the other `DEGRADE_P2P`
  ten seconds later; both returned to the main menu. The two clients' match
  clocks had drifted 12 s apart before that (17:10 and 17:22). So the full
  time and stored result of a Ranking Match are not yet observed.
- A second run on a machine with nothing else running (no keys pressed other
  than the stick and pass) played the 10 minute Ranking Match to full time on
  both clients, 0 - 0, with the same Team Stats on both
  (; half time is the same screen at
  clock 45). Match clocks stayed within 12 s of each other, and the earlier
  `SYNC_FAILED` did not recur. After the stats the clients sent `CMD_GET_MATCHID`
  and `CMD_LEAVE_ROOM` and returned to Quick Match Settings. No score push was
  needed (no goal). Whether the server stored the result was not checked; a
  match with a goal in Ranking Match was not completed.
- A debugger on the quick-match task (breakpoint at its dispatcher, 0xa9d5f0)
  stopped the client with a segmentation fault at its first search; attaching
  with no breakpoint and reading memory from an interrupt did not.

## Ranking Match result (OBSERVED, 2026-10-24)

Two clients, menu flags set by the dnshook `[[memory_write]]` entry (no
debugger), accounts pesax and bobx.

- The pairing ends with the connection check (`CMD_SEND_MATCHING_CHECK_RES`)
  and this client never sends `CMD_SEND_MATCHING_RESULT`, which is what seats
  a Quick Match player in the World. Unseated, its match reports were refused
  with no answer; the same gap in PES 2015 made both clients abandon at full
  time. The check now seats the player for PES 2014 as for PES 2015
  (`pes2021_world`).
- With it, a 10 minute Ranking Match ran to full time on both, and the first
  `END` pushed `CMD_WATCH_GAMEADDPOINT` (NORMAL_END) to both: the first ranked
  result this server has sent a PES 2014 client. Team Stats and Player Ratings
  matched on both.
- The Results menu (Next, Match Details, Highlights) takes a click on Next;
  the keyboard Return that left the stats did not select it. Next sent
  `CMD_GET_MATCHID` and `CMD_LEAVE_ROOM`, then `CMD_GET_BEGINNERRATING`
  (`rating_type` NONE) and showed "Calculating your Rating": the placement
  graph (Professional, Regular, Amateur) with "Matches Left 5", a subtitle
  shown as the raw "%s" and the player's name as "NotImplement"
 . The reply carried an empty
  `rating_list`; what the client reads from it is in "Placement graph" below.

## Placement graph (READ, 2026-10-24)

Read from the image with Ghidra on the dump; no client was run for this
section. Addresses are virtual addresses in the image.

- **Reply (READ).** The decoder is 0x164de90 (reply class constructor
  0x164e580, request class 0x164e340, request encoder 0x164dcb0, listener
  creation 0xa6f700). It reads `rqid`, `result`, `rating_list` and
  `rating_list_num`. `rating_list` is an array of plain integers (one integer
  read per element, no nested record); the reply object holds the array at
  +0x148 and `rating_list_num` at +0x158. The 2013 field-name table lists
  `pid` and `is_mlo` beside `rating_list[`; this client reads neither.
- **Request (READ).** `rating_type` is a plain string at +0x160 of the
  request, encoded after `pid` (0x164dcb0). The Ranking Match flow sends
  `NONE` (OBSERVED). The image also holds `ML_MATCH`, `ML_MATCH_COACH` and
  `ML_DIVISION_n` strings (0x1d5078c-0x1d507bc) that the Master League
  uses; this server answers only `NONE` (or no value) from the World and
  leaves the others to the Master League handler.
- **What the handler keeps (READ, 0xa6f920).** It stores the integers into a
  record at index 0 to 4 (setter 0xa22770 drops an index of 5 or more, getter
  0xa22750 returns 0 beyond it) and the count of integers it iterated at
  record +0xc. The record is the Online client's rating record (constructor
  0xa228c0, 0x94 bytes), created on first use (0xa1bd10).
- **The screen (READ, 0xa6f880, 0x8f9f10, 0x8f9d10).** The graph's point list
  is first seeded from the table at 0x1b64b90, whose one value is 250 (0xfa),
  then each stored integer is appended. Each point is drawn as
  `value / 600.0` (the double at 0x1ac8e68) through the script call
  `setGraph` (string at 0x1b64c94). "Matches Left" is `6 - length` of that
  list, so an empty reply gives 5 (OBSERVED: 5) and a full five-match
  placement gives 0. The Professional, Regular and Amateur rows are drawn by
  the client; no row boundary is in this reply.
- **Subtitle and name (READ).** Both come from the result push, not from
  `CMD_GET_BEGINNERRATING`. The listener of `CMD_WATCH_GAMEADDPOINT` (request
  class constructor 0x1694960, listener vtable slot 0xa8a730) converts each
  `player_list` record (0x1a8 bytes) into a 0x88-byte row of the table behind
  0xdd9b90 (up to 22 rows, count first, rows from +8) and sets the table's
  "loaded" flag (0xa3aff0 sets it, 0xa3afe0 reads it). Row fields, from the
  conversion: pid (entry +0), `rating` (entry +0x9c), `oldrating` (+0xa0),
  `rating_compe` (+0xa4), the name from `pes_pname` > `name`, the index of
  `rating_type` in a ten-entry table (+0x80), of `skill_level_old` in the
  six-entry skill table (+0xc4) and of `side` in a two-entry table (+0xe4).
  The rank flow (0xb91260, returns `skip`, `return`, `beginner` or `normal`)
  takes the row whose pid equals the player's own id (0xa0d5d0) as the
  player and the other as the opponent, copies the name into the screen's
  name node (0x8f9870) and derives the tier from the rating (0xb91090: a
  difference under 200 is tier 1, 400 tier 2, 600 tier 3, 800 tier 4, 1000
  tier 5, otherwise the default 6) and shows the tier's message (0x878550;
  the message table has entries for tier 0 to 5 and none for 6; READ again 2026-10-27, see "Tier lookup" below). The 2013 form of the
  push this server sent for PES 2014 had `pid`, `team_id`, `skill_level`,
  `nickname_id`, `addpoint`, `point`, `oldrating` and `rating`: no name, no
  `side`, no `skill_level_old`, so every row's name was empty (OBSERVED:
  "NotImplement") and the tier stayed at its default (OBSERVED: "%s").
  INFERRED, not traced: which row field the subtitle's tier uses beyond
  `rating` and `rating_compe`, and that the own-id compare matches the pid
  this server sends; if the name box is still a placeholder after a match, the
  own-id compare (0xb914fc, `cmp ecx,eax` against 0xa0d5d0) is where to stop
  the client.
- **What the server sends (CHOSEN values).** One integer per ranked match
  the player has in the World's history, oldest first, at most five:
  `250 + (rating after the match - 500)` kept inside 0 to 600, 250 being the
  graph's own starting point and 500 the World's starting rating. After one
  more Ranking Match the graph should show its starting point and one more,
  and "Matches Left" should read 4. The name box should show the player's name
  (the push now carries `pes_pname`); the subtitle should show a tier name if
  the own-id compare matches, and stay "%s" if it does not.


OBSERVED (2026-10-24, two clients, a 0 - 0 Ranking Match): with both changes
the screen shows each player's own name (pesax, bobx) in place of
"NotImplement", one point at match 1 on the Regular line and "Matches Left 4".
The subtitle still shows the raw "%s"; the tier lookup that fills it
(0xb91090) is the open part. The Results menu's Next did not take a click in
this run; it advanced on its own when its countdown ran out.

## Further Ranking Match runs (OBSERVED, 2026-10-23)

- Quick Match Settings has Rating, Team Class Restrictions, Support Setting
  Level and Add Guest User and no match time: a Ranking Match is 10 minutes
  (the clock reads 90 minutes in 10 real minutes; half time at 45). The 5
  minute setting is in the Friendly Match room's General Match Settings only.
- Cancel while searching (Cancel > Yes) sent `CMD_CANCEL_MATCHING`, was answered
  with the `CANCEL` push and returned to Quick Match Settings, on the current
  build. Cancel after pairing was not reachable: the pairing, check and team
  select follow each other without a screen that offers it.
- A Ranking Match with goals: one client's goals reached both clients' scoreboard
  (1 - 0, then 2 - 1, 2 - 5 by the second half; `CMD_ADD_SCORE` from both) and
  the 2 - 5 half time Team Stats matched on both clients
  (, shown at half time). In that run
  the second half ended at about 49 minutes with `CMD_SEND_ABNORMALEND`
  `SYNC_FAILED` from one client and `DEGRADE_P2P` ten seconds later from the
  other, as in the first run, so full time of a Ranking Match with goals and
  the stored result and rating were not observed. A 0 - 0 match played to full
  time (above) did not abandon.
- Pause and give-up: keyboard keys that open menus (Return, Escape, space, p,
  Tab) did not pause the online match; the pause button is the pad's START and
  was not driven. Closing one client during the match instead made the other
  send `CMD_SEND_ABNORMALEND` `DEGRADE_P2P`, show "This match will be abandoned
  due to unforeseen circumstances.", then send `CMD_GET_MATCHID` and
  `CMD_LEAVE_ROOM`. It did not stall.

## Where SYNC_FAILED comes from (READ, 2026-10-23)

Read from the image (functions named by address; `match::Online`, vtable
0x1e1c734, and its message listener `match::OnlineCommandListener`, vtable
0x1e2be8c). No client was run for this section.

**The reason is a plain index (READ).** `CMD_SEND_ABNORMALEND`'s `reason` is an
index into an eight-entry string array at 0x22e1718 (registered at 0x19ea2a8,
accessor 0x1612e40, encoder 0xa812d0): 0 `SYNC_FAILED`, 1 `DEGRADE_P2P`, 2
`DEGRADE`, 3 `INJURY`, 4 `TIME_LIMIT`, 5 `GIVEUP`, 6 `GAMERELAY`, 7 `UNKNOWN`
(the request object, constructor 0xa81210, starts at 7). The match's event
queue (records of 0x30c bytes, singleton 0x20fc1f8, push 0xab2f10) carries
the reason as event type 5, payload word 1; the consumer (0xaa9050, case 5)
copies the payload into the request (0xa811f0). A second enum registered at
0x19e3d57-0x19e3e97 (`NAT_TYPE` 10 down to `DEGRADE_P2P` 3) is not the one the
request uses.

**Who posts payload 0 (READ).** Only `match::Online` vtable slot 24 (0x17ef470):
when the byte at `Online+0x3744` is set it clears it and posts event 5 with
payload 0. The byte pair `Online+0x3744/0x3745` is set to 0x0101 by slot 23
(0x17ef460), whose only caller found is 0x17f2980 inside the listener.
`DEGRADE_P2P` / `DEGRADE` are posted by `Online`'s per-frame event pass
(0x17f1770, payload `2 - (peer-to-peer link != 0)`), after the network layer
reports the link's quality has fallen. That is the other client's report ten
seconds later: its peer had left (INFERRED; the trigger of the quality verdict,
a virtual call at +0x18 of the object at `Online+0xc`, was not followed).

**What it compares (READ).** A lockstep state check over the peer link,
independent of the server:

| step | address | what |
|---|---|---|
| build | 0x17f3450 (called from 0x17f37c0 each frame) | every 30th frame (`frame % 30 == 0`) the sender fills a 0xe0-byte state with 0x17f2800, folds it with 0x181d990 into four dwords, stores them with the frame number at `0x22f66c0 + ((frame/30) % 0x78) * 0x14`, and sends the 20-byte record (word 0 = `frame<<2 | type 0`) to its peer with 0x17ec8f0 on channel 9 |
| state | 0x17f2800 | for each of 25 player objects (a table of 22 pointers at 0x20e5d94 and three more at 0x20e5dc0): the floats at object `+0x588` and `+0x590` (position x and z), and an integer sum of the three words at `+0x2e50`, `+0x2e54`, `+0x2e58`; then a float from the interface call at +0xe4 (`Online` slot 57, 0x17eeb90: the sum of 25 floats at `Online+0x3640`, cleared by the read; the writer is slot 56, called every frame by the player update 0x6b9150) and, in some modes, the local pad number |
| fold | 0x181d990 | three float sums over 22 values each, plus one dword (the integer sum plus the float term) |
| receive | 0x17f2e20 (listener) | message type = word 0 & 3 (20-byte records only): type 0 is a state record, type 1 is "your check failed", type 2 is a different control message (two bytes, interface call +0x64) |
| compare | 0x17f2b80 | if the slot already holds a record for the same frame (the peer's arrived first or the local one was built first) the two records are compared with 0x181da90; a record for a later frame (up to 2000 frames ahead) replaces the slot |
| verdict | 0x17f2c62 | on mismatch: send a type 1 record to the peer (0x17ec8f0), then 0x17f2980, which sets the failed flag (slot 23) unless it is already set (interface call +0x70) |

The comparison (0x181da90) is exact. Each float is compared with `!=`, so there
is no tolerance, and a NaN in any term never equals itself: a state that holds a
NaN fails at the next checkpoint even when both clients computed the same thing
(INFERRED hazard, no NaN observed). A type 1 record from the peer sets the flag
on the receiver too (0x17f2980), so both clients normally post `SYNC_FAILED`; the
first run's pair (`SYNC_FAILED` then `DEGRADE_P2P`) fits the client that was
behind not having reached the checkpoint before the other left (INFERRED; if the clocks' 12 s difference is game time, it is about 80 frames of
lead, two or three checkpoints, at the match's 90 game minutes in 10 real minutes).

**Server and relay take no part (READ, with the limits stated).**

- The records travel client to client over the match's peer link (channel 9 of
  the multiplay layer, `ntl` mode `MODE_P2P`; the same library has `MODE_CS`).
  No server command carries them, and nothing the server sends enters the
  simulation: the in-match event consumer (0xaa9050) writes the results of
  `CMD_ADD_SCORE`, the phase reports and the others into local state only, and
  a reply other than `NOERR` ends the match (the 2013 behavior; not re-read for
  2014). `CMD_TEAM_DATA_SYNC`, `CMD_USER_DATA_SYNC`, `CMD_SYNC_MATCHPLAN_DATA`
  and `CMD_BL_DATA_SYNC` are peer messages as well (this doc's command tables).
- `CMD_GET_GAMERELAY`'s reply is stored by 0x1628710 (`gamerelay_index`,
  `ip_addr`, `port`, `sg_identifier`, `game_sycom`); the table `SC`/`P2P` is at
  0x19e3958. A Friendly Match Lobby room and a Ranking Match are answered
  `game_sycom` `P2P` with no relay record, so those matches are peer to peer.
  The client-server link `SC` names was read 2026-10-28: the stack is the one
  later clients have under an older DLCP layer, with its own 10-byte link key
  (`docs/konami-game-relay.md`, section "PES 2014"), and the relay is offered
  to Team Play (`MULTI`) rooms when `[game_relay]` is on. Nothing in the check
  above depends on the relay either way: the same records would cross it.
- `CMD_GET_GAMERELAY_QUALITYCHECKLIST` answered empty (`quality_check_data_num`
  0) cannot cause this: the quality list feeds the relay choice and the
  `GAMERELAY` reason (6), not the state check.

**What differs between the abandoned and the finished matches (OBSERVED, not
explained).** The two matches with goals before half time (10 minute Ranking
Match) abandoned about four game minutes into the second half; the 0 - 0 Ranking
Match and the 5 minute Friendly room match (1 - 0) did not. The state check
runs from kick-off in all of them, so a plain sampling or timing fault would not
spare the first half. The state holds player positions and a per-player word, so
what a goal and the half-time restart change in the simulation is the place to
look: the cursor-to-pad assignment and the second-half side swap are the
candidates (INFERRED; PES 2019's equivalent check failed on the first real input
because the two clients numbered the match differently, `docs/konami-game-relay.md`).

**What the next client run should show.** a local client-run script
(breakpoints 0x17f358c, 0x17f2c05, 0x17f2c62, 0x17ef460), one run per client:
the `[LOCAL]` lines of the two clients give the four dwords per 30-frame
checkpoint, so the first frame at which they differ is the divergence; the
`[STATE]` dump of that frame names the player and axis. `[CMP]` prints what the
receiver compared and `[MISMATCH]` / `[SYNC_FAILED]` the verdict and its stack.
If the first differing frame is the first kick-off after a goal or the second
half, the cause is a per-client input to the simulation (match setup, cursor
assignment); if the dwords match until a NaN appears, it is the float hazard.
The spec perturbs timing: confirm the divergence once without it.

**What the next client run showed (OBSERVED, 2026-10-23).** Three two-client
runs with a local client-run script on both clients (hook flags, own
cores, DXVK; the spec's breakpoints are on the match path only):

- Both clients' `[LOCAL]` dwords were identical at every checkpoint from the
  first kick-off until the first difference, in every run, so everything the
  server sent before the match (teams, line-ups, game environment) produced the
  same simulation on both: nothing server-side differs between the clients.
- Run 1 diverged at frame 19650, run 2 at frame 14610. Neither is a kick-off
  after a goal nor the second half (no goal had been scored), and the state
  values are finite in both (no NaN). Run 1: a player-to-player contact
  (another player's x jumped by 0.6) and the second dword (`d1`) differing by a
  few units in the last places; one player's x and z differed by 1e-5 and 1e-4.
  Run 2: the first dword (`d0`) differed, one player's x by 0.04 (35.6617 and
  35.7042) while it was running at the same speed on both clients the
  checkpoint before. The mismatch (`[CMP]`, `[MISMATCH]`, `[SYNC_FAILED]`) was
  logged on one client and `CMD_SEND_ABNORMALEND` `SYNC_FAILED` and
  `DEGRADE_P2P` followed, as in the runs without a debugger.
- Run 3 gave neither client any key input after kick-off: all 1294 checkpoints
  to full time (88 minutes of play, 0 - 0, the same Team Stats on both) were
  identical. Runs 1 and 2 held direction and sprint keys on both clients
  alternately. So the divergence appears only with player input, and not in a
  match of computer-controlled players, which excludes a per-client float or
  setup difference in the simulation itself. INFERRED: a key press reaches the
  two simulations on different frames (the input exchange is peer to peer over
  the clients' own link, not through this server); where that frame is chosen
  was not read.
- The earlier 0 - 0 Ranking Match that played to full time had key input too, so
  input alone does not always diverge.


**Relay logs of the three Team Play matches (OBSERVED 2026-10-28, hub at trace,
`[game_relay]` on; READ for the sender rule).**

- Who sends a record (READ, `FUN_017f3450`): at each 30th frame the client
  asks `FUN_017ec820` for its own match-layer id and walks the pad table
  (24 entries of 0x68 bytes); the first entry in use decides. Only the client
  whose id equals that entry's id sends the record (`FUN_017ec8f0`, 0x14
  bytes), the other client only receives and compares. So the check is
  one-way by design and a node that never sends records is not a fault. The
  logs agree: match 1 had records from node 1 only (1 to 238 items, one every
  0.55 s), match 2 from node 2 only (550 items), match 3 from node 1 only
  (1104 items, to full time). Which node holds the first slot changed between
  matches; the slot order is the order the decoder first saw each node.
- The receiver's only transmission is the verdict: a 4-byte `01000000`
  (word 0 = type 1) on port 9, sent once, 15 ms after the failing record, then
  `CMD_SEND_ABNORMALEND` `SYNC_FAILED` from both clients 35 ms later.
- Completeness (OBSERVED): in all three matches the item numbers of the
  sending node are consecutive (no item missing or repeated) and the frame in
  word 0 (`>> 2`) advances by exactly 30 from one record to the next. Every
  item was delivered once to the other member behind the sender's source
  header, the sender got no copy. Nothing was reordered. A lost, duplicated
  or reordered record would show as a gap in either series; there is none.
- Match 1 failed at the first record after a goal. `CMD_ADD_SCORE` (clock
  7114) was reported by both clients at 22:17:20.10 and .12, the last matching
  record was frame 7110 and the mismatching one frame 7140. Both clients saw
  the goal on the same frame, so the goal itself was not applied on different
  frames. Match 2 failed at frame 16440, about 3650 frames into the second
  half, with no goal. Match 3 had a goal-free first half and ran to full time.
- Port 7 (the commands) is built by the hub in one task: each client message
  is queued, in arrival order, to every member as `node << 3 | 4` plus the
  message. Both members therefore get one identical sequence by construction
  (test `pes2014_state_check_records_and_commands_arrive_whole_and_in_one_order`
  with interleaved senders). The hub logs only the first 1024 port 7 items a
  node, so the failing stretch itself was not logged per item.

**Verdict (2026-10-29).** The relay is not the cause. The same failure was
seen over the peer-to-peer link (this section, above) with no server in the
path of the commands, with identical input records on both clients; the relay
runs show the records and commands delivered whole, once and in order. The
check compares the clients' own simulations, and a state that differs after
identical input is a divergence inside the client (INFERRED: a per-client
value enters the controlled players' movement; heading differences of a few
degrees were measured, see above; the camera-relative stick conversion and a
render-timing term remain the candidates, not read). Port 9 needs nothing
more from the server: the sender does not expect its own record back (it
compares against its own table entry, `FUN_017f2b80` from `FUN_017f3450`), and
there is no acknowledgement or ordering requirement in the receive path
(`FUN_017f2e20` files a record by frame number, up to 2000 frames ahead).

**What a test harness must avoid.** Holding stick directions on both pads
for minutes. In every run that failed, both pads were driven continuously
with sprint, pass and shoot; the runs with no input after kick-off compared
1294 checkpoints equal, and a 0 - 0 match with input played through. Input
that is sparse (a few presses, released) leaves little for a per-client term
to act on. Do not read a `SYNC_FAILED` from a held-key harness as a server
fault; use the no-input match for server checks and a short input burst for
input checks.

**What a client rerun must show.** To decide the open cause: run
a local client-run script and a local client-run script
with the relay on, plus a breakpoint on the controlled player's heading write
and on the camera yaw it reads, on both clients. A rerun that fails again
should show identical `[LOCAL]` dwords up to a frame, the same input record
counts for that frame on both clients, and then a differing player heading;
the term that differs between the clients at that frame is the cause. A
harness change alone (taps instead of holds) should show whether the failure
rate falls without any server change.


## The match's input buffer and the server's delay values (READ, 2026-10-23)

Static only, no client. Addresses are the image's.

- **Strict lockstep (READ).** The match object (`match::Online`, vtable
  0x1e1c734) keeps one ring of 300 frames per pad, 24 pads, 0x232 bytes a frame
  (the slot is `frame % 300`; the arrays at 0x17ede00-0x17edf90, 0x17ee0a0 and
  the per-frame step 0x17f0270). `0x17edf90(frame)` answers 0 (a pad's input
  for that frame has not arrived: the step returns without advancing), 1 (all
  present) or 2 (a pad is 300 or more frames ahead). The frame counter
  (`Online+0x3748`) only advances after the step has consumed the frame's
  records, so a late input stalls both clients and cannot be applied on
  different frames by either. The packet decoder is 0x17eec56 (per-pad
  queues at 0x22e6f60 and 0x22e71e8, 0x88 bytes a sender) and the packer
  0x17ef6a0.
- **Speed follows the lead (READ).** After each step 0x17f0270 asks 0x17ece60
  (the object at `Online+0xc`, call +0x10) for a speed factor from the difference
  between its frame and the newest frame heard from the peers (0x17ee000) and
  stores it in the system object's field +0x24 (0xbfcf40, the value the system
  object's constructor sets to 60). That is a time scale for the render
  loop and is not part of the checked state.
- **Server values (READ).** `CMD_SET_CURRENTPLAYER`'s reply carries
  `green_delay`, `yellow_delay`, `red_delay`, `delay_frame_2players`,
  `delay_frame_4players` and `max_input_delay_frames` (decoder 0x166ec80:
  result offsets 0x20c-0x214 and 0x22c-0x234). Two consumers copy them: 0xa196c0
  stores `check_lobbygame_ping_diff`, `check_game_ping_max` and
  `delay_frame_2players` in the online system object (0x20fb808, singleton
  getter 0xa0d5c0) at +0xa8, +0xac and +0xb0, and 0xa71912 passes
  `delay_frame_4players` and `max_input_delay_frames` to two setters (0xa1ff80
  and 0xdb4410, fields +0x64 and +0x5c of two small objects). No code in the
  match (0x17eb000-0x17f6000) calls the singleton getter, either getter of
  those two fields, or reads the online system's +0xb0; the readers found of
  the +0x5c field (0xdb4420) test it as a flag (zero or not) in menu code. So
  no server delay value was found reaching the match's input scheduling, and
  the values this server sends (2, 3, 8 and tiers 0, 1, 2, all CHOSEN) were
  left as they are: nothing read says they are too small.
- **Debug properties (READ).** The strings `input_delay`, `max_delay`,
  `target_ip_address` and `topology_star` belong to a developer property list
  (0x1e2c36c-0x1e2c418, with the command-line style `DELAY=`); `input_delay`
  has no reader in this image.
- What was not found by reading alone: where a pad's input for a frame is first
  written into the ring. The next section answers it from a client run.

**Three clients: is the port 7 stream the same for all (2026-10-29).** Asked
because the server builds port 7, so a stream that differed between members
would end in `SYNC_FAILED` and look like a client divergence. Read from the
three-client server log (three matches in it: one to full time, two ended by
`SYNC_FAILED`) and from the decoder (`FUN_017eebc0`, ring consumers
`FUN_017ee0a0`, `FUN_017edf90`).

- READ, how the client applies a port 7 message. There is no frame or tick
  tag. Each message is `source << 3 | flags` plus bytes of that source's byte
  stream; the decoder keeps a partial record per source, completes a record
  when the event type's length has arrived, and stores it in slot `count %
  300` of that source's pad, `count` being the number of records that pad has
  received. The step applies slot `frame % 300` of every pad and waits until
  every pad has a record for the frame. So: a late message only stalls the
  step; a record missing from, or added to, one source's stream shifts every
  later input of that pad on that client for good; the order in which
  different sources' messages arrive does not matter; one source's order and
  completeness do. A packet whose source is not in the session's pad table
  (`param_1[0xdde] + 0x48`, 24 entries of 0x68 bytes, `id` and `used`) is
  discarded by the read loop; how that table is filled for a third node was
  not read.
- READ, our construction for three nodes. `relay_messages` queues each
  sender's messages to every ready member, sender included, as one list per
  item, in the order the hub processed them, one lltcp sequence number per
  message; the lists are the same for every member by construction, and the
  node byte (`node << 3`, 1 to 3) fits the first byte. Test
  `pes2014_port_7_with_three_members_is_one_stream_for_all` pins that three
  members, three interleaved senders, items of one and two messages and a
  multi-byte command give all three the same sequence with each sender's
  order kept. Nothing here differs between two and three nodes.
- OBSERVED in the log: no `item on a port the client has not opened`, no
  `messages held until the member opens the port`, `dropped=0` at the end of
  the session, and the first 360 to 730 port 7 messages queued to each of the
  three members (the stretch `link out` kept: it stops after 2000 datagrams
  a link) are byte for byte equal across members.
- OBSERVED, port 9 in the three matches. Node 1 was the only record sender in
  all three (2176 records, node 2 sent only the two verdicts, node 3 nothing).
  Item numbers are consecutive and the frame advances by exactly 30 every
  record in each match (818 records to frame 24510 in the full match; 574 to
  frame 17190 and 784 to frame 23490 in the two failed ones), so no record was
  lost, repeated or reordered. In both failed matches the verdict `01000000`
  came from node 2, 43 ms and 7 ms after node 1's record for frame 17190 and
  frame 23490, and all earlier records of the match had matched on node 2 (a
  mismatch ends the match). So the state of node 2 and node 1 was equal at
  frame 17160 (23460) and differed at the next checkpoint: an abrupt event
  inside one 30-frame window, not a drift. The other two members posted
  `SYNC_FAILED` within 50 ms because the verdict is a shared broadcast.
- NOT OBSERVABLE from this log. The failing window itself: the hub logs the
  first 16 port 7 items of a node and then only counts at powers of two, and
  keeps no per-member delivered count, hash or backlog. Whether node 2 had
  the same port 7 records as node 1 in that window is therefore not shown by
  data; it follows from the construction (READ) and from the stretches that
  were kept (OBSERVED).

Grading: server-built port 7 correct and identical for three members: READ and
pinned by a test, OBSERVED for the first minutes. The failure being a client
divergence: INFERRED, as before (peer-to-peer runs fail the same way with
identical input records); it is now known to be sudden and to involve the same
node pair twice, which a per-client term in the controlled players' movement
explains and a drift does not.

**Trace added for the next three-client run** (target `game_relay_sync`,
debug, PES 2014 links only, nothing computed otherwise):

- `state record` at every record on port 9: the sender, the frame, the four
  dwords, `sent[node:count ...]` (port 7 messages each sender has sent),
  `queued[node:count#hash+unacked ...]` (port 7 messages queued to each
  member, an FNV hash over them, and the lltcp messages not yet
  acknowledged), and `commands`, every port 7 message other than a bare `80`
  sent since the previous record, as `sequence:hex`, runs of `80` as `80xN`.
- `state check message other than a record` (info) for the verdict and any
  other type, with the same counts and the last 256 messages of every sender.

What each outcome of one failing run decides (three clients, the same room,
taps only, `RUST_LOG=info,game_relay_sync=debug`, repeat to a failure):

1. At the last record before the verdict, `queued` counts or hashes differ
   between members, or a member's count is not the sum of the `sent` counts
   (messages in flight aside): the fan-out lost, added or reordered a port 7
   message. A server fault; the first record at which they differ names the
   window.
2. Counts and hashes equal and complete, but one member's `+unacked` stays
   above 0 for several records before the verdict: delivery to that member
   lagged or lost; read the retransmit path for that link.
3. Counts and hashes equal, complete and acknowledged: the hub gave all
   members one stream. The divergence is in a client (a member that dropped a
   packet at the pad-table filter cannot be told apart from this; break at the
   discard in `FUN_017eebc0` on that client to exclude it). The `commands`
   lines then name the input events of the window, and `sync-check.spec` with
   the heading breakpoints above names the term.


**The failing run, 2026-10-29 (OBSERVED, outcome 3).** Three clients, an 11 VS 11
room at 5 min, two HOME and one AWAY, taps only, `RUST_LOG=info,game_relay_sync=debug`,
a build of origin/main at f74c33af. Tally: match 1 to full time (all three END),
one start voided (a client exited at the side selection, before any play),
match 3 ended in `SYNC_FAILED` from all three clients after the second half had
begun (frame 23160 of 24510).

- OBSERVED, all 1606 `state record` lines of the session (both played matches):
  the `queued` counts and hashes were equal for the three members at every
  record, and each count equalled the sum of the three `sent` counts (so no
  port 7 message was lost, added or reordered by the fan-out). Outcome 1 is
  excluded.
- OBSERVED, the unacknowledged backlog per member never exceeded 8 messages
  anywhere in the session and was 1, 3 and 2 at every record of the final
  stretch (23010 to 23160); it was 1, 0 and 2 at the verdict. A steady backlog
  of a few messages is the traffic in flight (each node sends about 60 idle
  messages a second). Nothing grew before the verdict. Outcome 2 is excluded.
- OBSERVED, the verdict (`01000000`, from node 2) came 44 ms after node 1's
  record for frame 23160, at the first mismatch after an equal record at frame
  23130. In that window node 1 sent a long event (`d4ad007f6d000000000000`, 11
  bytes, between its usual 5-byte `cab4fe0000` movement events) at its message
  23195, and node 2 sent only 5-byte movement events; node 3 sent none. The
  server relayed all three streams to all three members unchanged.
- Result: outcome 3. The hub gave every member the same complete port 7 stream
  and it was acknowledged; the divergence is in a client. INFERRED, as before,
  that it is a client-side term in the controlled players' state. NOT TESTED:
  the break at the pad-table discard in `FUN_017eebc0` (it perturbs timing and
  was not cheap on three clients), so a client that dropped the packet before
  the decoder is not excluded by data.
- Also seen. Match 1's full-time flow: two of the three clients sent
  `CMD_LEAVE_GAME` and were back in the room; the third, which had pressed
  Return through the result screens early, stayed on "Return to Match Room"
  (counter 0/3) and sent neither `CMD_GET_MATCHID` nor `CMD_LEAVE_GAME`; not
  explained, and it was restarted. A second Start Match in the same room after
  full time was accepted (no "Please wait until the current match in this Match
  Room has finished."), which confirms the `RESULTWAIT` fix on the client. A
  client also exited while joining its own stale room listing and another at
  the side selection, both with no code in the log (the same unexplained exits
  as in the first run).

## Where a key press enters the input ring (READ and OBSERVED, 2026-10-24)

**The write (READ).** The ring has one writer, the packet decoder
(0x17eec56, the tail of the receive function). It copies the 0x232-byte record
it has decoded into slot `count % 300` of each pad that belongs to the sender,
then increments the pad's count (`inc dword [ebx+4]`). Seven copies of that
store exist, at 0x17ef0c1, 0x17ef124, 0x17ef181, 0x17ef1dd, 0x17ef244,
0x17ef2ab and 0x17ef441 (the last is the tail case; the first six are the
unrolled pad groups). The pad blocks start at `[Online+0x3758]`, 0x292a4 bytes
each: +0 the pad's state word, +4 the count of records received, +8 the ring.
Nothing carries a frame number: the step (0x17f0270) consumes slot `frame % 300`
of every pad and then advances the frame, so the record at index n is applied on
frame n on every client that has received n records from that pad. A key press
has no scheduling offset of its own; its frame is the pad's record count at the
moment the sender packs it (packer 0x17ef6a0, called from 0x17ef8b0 and from
0x17f00f6). Counts are consecutive: records without an event byte sit between
the event records.

**The local pad goes through the same decoder (OBSERVED).** The breakpoints on
the seven stores fired for the client's own pad as well as the peer's, so local
and remote input are stored by the same code at the same index.

**Pad order (OBSERVED).** In the pairing push both clients received the same
member list: the owner (`is_owner` YES, `matching_order` 0) is pad 0 on both
clients and the other member (`matching_order` 1) is pad 1. A pad's state word is
2 on the client whose keyboard drives it and 1 on the other. So the pad index is
the member's `matching_order`, supplied by the server, and the same on both
clients.

**One key, two clients (OBSERVED).** One Ranking Match, both clients running
a local client-run script (the seven stores, printing pad, state,
the pad's count, the frame being simulated and the first 16 bytes of every record
with an event byte below 0xf8) together with `sync-check.spec`. Client A (pad 1)
had one direction key held a quarter second. Both clients logged the same 15
consecutive records for pad 1, counts 1359 to 1373, with identical bytes (type
byte 0xb9, then `feb400b9`). The key landed on the same frame number on both
clients: offset 0. A key on client B (pad 0), sent afterwards, did the same for
pad 0 (13 records, identical counts and bytes). Over the whole match (22,318 event
records) every (pad, count, first 16 bytes) was identical on both clients; the
two logs differ only by two records at the very end. The offset is therefore not
tied to which client is the owner or to pad order.

What differs between the clients is the lead of a write over the frame each
client was simulating when it arrived (count minus current frame, sampled every
120 records): a client's own pad was written 0 to 13 frames ahead of its own
simulation and the peer's 0 to 22 frames ahead, and at the same count the two
clients' simulated frames were often several apart (for example 52332 and 52327
at count 52340). The lead changes when a record arrives, not which frame it is
applied on, because the step waits for every pad's record for the frame
(`0x17edf90` answers 0 until all are present).

**The checkpoints diverged anyway (OBSERVED).** Both clients were driven with
alternating held direction, pass and shoot keys for the whole match. All
1,747 checkpoints from kick-off to frame 52380 (about 82 game minutes of a 0 - 0
match, both halves' kick-offs included) were identical. At frame 52410 the second dword (`d1`) differed and the clients ended the match
(`CMD_SEND_ABNORMALEND` `SYNC_FAILED`, as before). The state dump names the
difference: of the 56 words only two differ, 36 and 37, one player's x and z
(client A -12.9408 and 14.8253, client B -12.8685 and 14.7358). At the previous
checkpoint that player was at (-14.804, 13.9739) on both. He moved 2.048 units in
30 frames at a heading of 24.6 degrees on A and 2.080 units at 21.5 degrees on B:
a few degrees of heading and 1.5 percent of distance. All other players, and the
ball word, were identical.

The input records for that interval were identical on both clients, count for
count. Pad 1 (client A's) sent event records up to count 52380 and none from 52381
to 52412. Pad 0 (client B's) sent no event records before count 52388 in that
stretch and 25 from 52388 to 52412 on both clients (`fe0000b9`, then
`ff3b00b9` from 52396, one `00000081` at 52404). The diverging player's own
history on client A: heading 20.1 degrees over the 30 frames before 52380, so
he was already running, and the two clients agreed on his position to the last
digit at every checkpoint until the one after pad 0's first event record. Which
pad, if any, controls him was not read (INFERRED only that the change follows
the start of pad 0's input).

**Conclusion.** The cause is not the scheduling of input and not a value the
server supplies: the same record is applied on the same frame number on both
clients, the pad index is the server's `matching_order` and is the same on both,
and the pairing member list is the same on both. The divergence comes from
something in the simulation of a pad-controlled player that is not in the ring
and differs per client (INFERRED, not located). Candidates, in the order the
data fits them: a conversion of the stick bytes to a world heading that reads
local state such as the camera's orientation (stick directions are
camera-relative; it would also explain why a match with no input never diverges),
and a time step or turn rate that is read from a per-client clock (the step
stores a speed factor derived from the lead into the system object's frame rate
field 0xbfcf40, and the clients' leads differ, so the values presumably do;
it is not part of the checked state, and whether a player's update reads it
was not read). What the next run should measure: the heading and position of the
controlled player on both clients on every frame from the first event record
after a gap, and the camera yaw and the system frame-rate field at those frames.

## Login identity across launches (OBSERVED and BUILT, 2026-10-24)

OBSERVED: two clients (Login IDs `pe` and `bobby`, saved by the client) that had
created user data earlier in the day were asked to "Create New User Data" again
after a relaunch against the same server with its accounts file and database on
disk. Their `CMD_LOGIN` `hash` values were `mixNs4PUt0oELL1erQoryQ==` and
`RXjsJYAkcXk+M2oNCK2eCA==`. An id taken from `hash` therefore differs between
launches and every launch was a new account, which lost the player's records.

Cause, INFERRED: `hash` covers something that changes per launch or per
connection (a challenge code, as PES 2013's handshake `hash` does:
`md5(uname || challenge || secret)`). Not read: how the 2014 client computes
`hash` was not decompiled. Earlier runs (2026-10-23) saw the same value for one
Login ID across logins inside one client run, so the per-launch part is not
re-drawn per connection.

What is stable and reaches the server before the login: the HTTP post's
`konami_id`, the Login ID (OBSERVED in every run), followed by
`CMD_GET_CHALLENGECODE` and `CMD_LOGIN` (the order in the gate sequence above).
`CMD_LOGIN`'s `username` is empty or the typed Login ID (OBSERVED), and neither
the login nor its connection carries the remote address.

Built (`KonamiLogins::session_konami_id`, `AccountHandler::login_id`), not yet
verified on a client. A PES 2014 login plays as the account filed under the
Konami ID, in this order:
1. `username` equals a Login ID that was posted (case-insensitive).
2. `hash` was already tied to a posted ID (a later connection of the same run).
3. `hash` equals `md5(username || challenge || secret)` (or with the Login ID
   as the name) for a posted ID's issued secret and a challenge this connection
   was issued, with the challenge as bytes or as its text (INFERRED shape).
4. The oldest posted ID no login has claimed in the last 60 s (CHOSEN: post,
   then login). Two clients logging in one after the other each get their own
   ID; two interleaved posts are told apart only by step 3.
5. No post known: the first eight bytes of `hash`, as before.

The account id is the first eight bytes of the MD5 of the lowercased Login ID
with a title tag (CHOSEN). An account created under a `hash`-derived id before
this change cannot be recovered: nothing links that id to a Login ID.

First retail run of this (OBSERVED 2026-10-24): no login was tied and both
Login IDs were asked to create user data. Two causes, both fixed and not yet
re-run on a client: the server's PES 2014 account handler was built from
`Pes2021Config`, which did not carry the Konami ID record the asset service
writes into (it now has `konami`, set from the same instance in
`pes-server`; `a_relaunch_with_another_hash_finds_the_player_created_before`
goes through that config), and a two-character Login ID fails the panel's
username rule (3 to 32 characters). In open mode such an ID now plays: no panel
account is created for it and its post is recorded for the login identity;
registered mode still refuses it.

Open: step 4 is a guess about order. If a client logs in on a connection
without a fresh post and with a hash not seen before, it falls to step 5 and is
a different player for that connection.

Expected on a relaunch: after the Login screen's OK, the player list holds the
name created earlier, with no "Create New User Data" screen. A Login ID never
used before still gets the Create screen once.

Verified (OBSERVED, 2026-10-24, 6380b71d, two retail clients, persistent
server state): the first login with each Login ID made one new account
(`pe` 2069983225, `bobby` 2129542995) and asked for User Data once; after both
clients were relaunched against the same server, both logged in to the same
two accounts and went straight to the main menu. The "tied to its Konami ID"
log line did not appear in either run, so which resolution step matched is not
known from the log.

## Open

- The login command (`CMD_LOGIN` here sends `username`, `hash`, `platform`,
  `registration_code`, `patch_version`, `dlc_version`, `has_onlinepass`) is answered
  from the 2017 handler without a client having sent it; `first_login` is not sent.
- Master League Online values: the squads come from PES 2014's own `Player.bin`,
  `PlayerAssignment.bin` and `Team.bin` when `[pes2014] game_dir` is set (CHOSEN; PES
  2013's rosters otherwise). READ in a retail install: assignments are 16 bytes, the
  player at +0x04, the team as a u16 at +0x08, the shirt number in the byte at +0x0b, in
  squad order; `Team.bin` is 408 records of 1,332 bytes with the id as a u16 at +0x04;
  team 140 ("ML DEFAULT EUROPE") holds the same 28 players and numbers as PES 2013's.
  OBSERVED, one client: a new club's Squad List shows those 28 by their PES 2014 names.
  The capacity model and the league limits are CHOSEN.
- The HTTP kinds are served and tested against the decoders; no client has fetched them.
- The pushes of "World pushes and block watches": none has reached a client. Open
  there: whether the end notices should go to the peer only, the room's `WAITING`
  state after a room match, and `CMD_WATCH_SERVERMATCHEND`'s trigger.
- The version comparison site.
- Which client state opens a connection to the ACCOUNT, MENU or VDPCHAT entry of
  the list; the boot path uses only the GATE entry's port (above).

## Rankings and friends: what the client has (READ, 2026-10-24)

From the retail image's string pool (`pes2014.exe`):

- Rankings. The lua menu scripts include `Online/MenuOnlineRanking`,
  `Online/Information/InformationRanking` (return label `ret_info_online_ranking`),
  `Online/Information/InformationOldMatchRecord` and `InformationUserList`,
  and the layouts `netUserRanking.bin` and `rankingUser.bin`; the callbacks are
  `do_get_online_ranking_byid` and `CmdGetRanking`/`CmdGetRankingByid`. So the
  board is reached from the Information side icon (the icon the menu flags add),
  entry Ranking (INFERRED from the script name). The HTTP replies are the
  ones in "HTTP rankings and URL kinds" (`/pes2014/rank`, `/pes2014/rank_byid`),
  served from PES 2014's stored match results (`ml_documents` hands
  `pes2014_http::document` the PES 2014 players).
- Friends. The only friend command left in the image is `CMD_SEND_FRIENDREQ`
  (errors `ERR_FRIENDCOUNTFULL`, `ERR_INBLACKLIST`, `ERR_INFRIENDLIST`) and
  `CMD_GET_FRIEND_PES_INFO`; there is no friend list, accept, remove, mail or
  black list command or script. The request is sent from the post-match menu
  entry Add Friend (lua `Match/MatchAddFriend`, event `addFriend`, next to
  Gamer's Card and Player Rating; INFERRED). The server acknowledges it with
  NOERR and keeps nothing, because no screen exists that could show or accept
  a request.

Checks for a retail client, with the menu flags set, cheapest first:

1. One client: Information (side icon) > Ranking. Expected before any match:
   the board opens (empty or only the player). The server log shows
   `PES 2014 document fetched path=/pes2014/rank`.
2. Two clients after a Ranking Match to the result: the same screen lists both
   players with rank, rating and win/draw/lose counts. Rows missing with the
   fetch logged means the players are not tagged "pes2014".
3. Two clients, after the match, on the post-match menu: Add Friend. Expected:
   no error dialog (a refusal would show the `ERR_*` text); the server log
   shows `CMD_SEND_FRIENDREQ` answered NOERR.

Results, 2026-10-24 (OBSERVED, two clients, Login IDs `pe` and `bobby`):

1. The side icon is labelled Statistics on this client; its menu is Online
   Information, Data Pack Update, User Details, Overall Ranking Match
   Rankings and Results from last 20 online matches. Overall Ranking Match
   Rankings fetched `/pes2014/rank` and showed the PES 2014 players with a
   rating, board pages 1/5 and the Last Updated time
  . The rows are four PES 2014 accounts
   from earlier runs (two named bobx and two named pesax), each with one drawn
   Ranking Match at 500; no other title's player appeared.
2. A further Ranking Match to full time (0 - 0) gave Results, the rating
   placement screen (subtitle still the raw "%s") and back to Quick Match
   Settings on both clients.
3. No Add Friend was offered: not on Results (Next, Match Details,
   Highlights), not after the placement screen, and not in the pre-match User
   List, whose entry opens User Details (`CMD_GET_PLAYERINFO`, then
   `/pes2014/avatar`;). `CMD_SEND_FRIENDREQ`
   was never sent. A Friendly Match Lobby room's User List is the one place
   not yet looked at.

## Local pads and the guest dialog (READ, 2026-10-27)

The Add Guest User dialog (`Online/Guest/GuestDialogPadEnter`, update
`0x8ec970`) did not close on START from a second controller in a Ranking
Match run (OBSERVED: ids 0x02e0 and 0x028e, held; gdb at `0x8ec9a2`: slot 1
present, slots 2 and 3 empty, the bit false). Cause, READ from the image:

**The test.** For pad slots 0 to 3 the dialog skips the host's slot
(`[this+0xf4]`), takes the pad object from `0xe43310` (the input manager at
`[0x2110500]`, vtable `0x1c888bc`, `getPad` = slot 2, `0xe456c0`), and calls
slot 7 of the pad object's vtable (`0x1c88a30`) with 0x1b. That is
`0xe46690`: the Click bit set (rising edge since the last update; Press is
slot 6, `0xe44eb0`), and false when 0x1b is not below the pad's digital
button count, the first u16 of the descriptor at `[pad+0x38]`.

**Where logical 0x1b comes from.** The engine's built-in tables (selected by
`0xe471d0` when a slot's spec is empty, "@auto") have destinations B0 to B17
only, so the count is 18 and 27 is out of range: XInput pad `0x1c88b08`,
DirectInput product `0x028e045e` (`0x1c88ca0`) and `0x0268054c` (`0x1c88bd0`).
Any other DirectInput product is used unmapped (its own count, no table).
Destination ids above 17 exist only in the spec the game builds from its
key config at `0x5817f0`: for each of 24 actions the dests of group k (table
`0x1fbcef0`: `B(k)`, `B(k+19)`, `B45`, and for some actions `B16/B35`,
`B17/B36`, `B37` to `B40`, `P4`, `P5`; actions 16 to 23 are `B37` to `B44` with
`M1 P1 M0 P0 M3 P3 M2 P2`) are each followed by the action's source token
`<type letter><index>` (`"BAXxPpMmVvHhUDLRK"` at `0x1aba22c`, so `B7` is raw
button 7, `U0` the POV up, `K28` the Enter key). So 0x1b = 27 = `B8 + 19`,
the alias of action 8, which is START in every default table (XInput source
`B4`, DirectInput Xbox 360 source `B7`). Other menu code tests 0x21 to 0x25
(`B33` and `B34` alias left and right, `B35` and `B36` alias actions 2 and 1,
`B37` aliases up and the left stick); `B45` (0x2d) is "any button".

**Which spec a slot gets.** The key config is `settings.dat` under
`Documents\KONAMI\Pro Evolution Soccer 2014` (`0x588960`, 0x168 bytes, magic
`WECF`, version 0x67, no checksum; read into `0x20e2988`, `[settings+0xb8]`).
Absent, the defaults at `0x588a10` apply: flags `0x3c`, key-config slot 0
(keyboard, GUID_NULL, pairs from `0x1fbd964`: A X D W Z C Q E V B, numpad and
arrows) and slots 1 to 4 all pairs (B,0). Flags bit 4 is XInput mode
(`0x581c90` passes it to the input library as `+0xc`):

- Bit 4 set (the default): only pad slot 0 gets a spec, the fixed XInput
  layout joined from the pointer table `0x1fbcdb0` (`B0B14 B1B12 ... B8B4
  B27B4 B45...`: START `B4` also sets 8, 27 and 45). Pad slots 1 to 3 keep
  "@auto", so their count is 18 and Click(27) cannot be true on any
  controller. The host's START on slot 0 works.
- Bit 4 clear: pad slot n (0 to 3) gets the spec of key-config slot n+1 and,
  if that slot's GUID is not GUID_NULL, is pinned to the device with that
  instance GUID (INFERRED from the GUID compare `0xe44d80`, the table at
  `[mgr+0x94]` and the flag `[mgr+0xa4]` that `0xe45650` tests).
  An all-(B,0) slot makes raw button 0 fire every action, including 27.

**Which device is slot n (INFERRED where noted).** `0xe45650` returns
`hid.getPad(n)` unless pinned. The input library's pad index (`0xda3890`):
with XInput on, indexes 0 to 3 are XInput users 0 to 3, present when
`XInputGetCapabilities(user, 1)` (`0xda2e30`) succeeds, and DirectInput pads
start at index 4; with it off they start at 0. DirectInput pads are every
attached game controller of `EnumDevices(DI8DEVCLASS_GAMECTRL)` (`0xda4940`,
callback `0xda4810`), appended in enumeration order (`0xda46e0`); with XInput on,
a device whose `DIPROP_GUIDANDPATH` path contains `IG_` or `ig_`
(`0x1c77eb4`, `0x1c77ebc`) is skipped, because the XInput pad stands for it
(`0xda3b90`). Keyboard (`GUID_SysKeyboard`) and mouse are separate lists. The
product id compared at `0xe474c1` is `[desc+8]+0x228`, the `DIPROP_VIDPID`
dword (`pid << 16 | vid`), so an Xbox 360 pad is `0x028e045e`; the descriptor
byte at `+7` is 1 for DirectInput and 2 for XInput.

**What the next run needs.** Raw START on a second controller is not enough
in the default (XInput) mode, whatever its ids. Write the DirectInput-mode
file with a local client-run script <out>` to
`Documents\KONAMI\Pro Evolution Soccer 2014\settings.dat` before launch. It
sets flags `0x2c`, key-config slot 1 (pad 0, the host) to the engine's Xbox 360
DirectInput layout and slots 2 to 4 to START on raw button 7, other actions on
button 0. Both controllers then appear as DirectInput game controllers in
enumeration order, the host's slot being the one that pressed START at the
press-start prompt (INFERRED from PES 2013, `docs/pes2013-live-commands.md`).
Check before pressing: gdb at `0x8ec9a2` for the guest slot, read the u16 at
`[[pad+0x38]]` (46 in this mode, B0 to B45; the XInput layout on slot 0 has 52) and the bit at `[[[pad+0x18]+8]+4]`
after START. If the count is 18 the file was not read or its bit 4 is set (wrong folder or
size); if it is 52 and the bit stays clear, the controller's raw START is not
button 7: pass `--guest-start N` or read which of `[pad+0x3c]->[0]`'s bits the
START press sets. INFERRED, not run: that the test controllers enumerate as
DirectInput game controllers with START as button 7, and that slot order is
enumeration order.

**Run (OBSERVED, 2026-10-27).** The generated file was installed as `settings.dat` in both clients' Documents folders (neither had one). Each client was given its own two virtual pads (host pad created first, guest pad second) and saw only those. Match > Ranking Match > Quick Match Settings > Add Guest User opened the dialog, START on the guest pad closed it, Select Personal Data (Data 1) followed and "Added Guest User." was shown on both clients; the pad counts were not read with a debugger since the dialog closed. Both `CMD_START_MATCHING` requests carried `has_guestplayer` YES, the search paired at once, and the clients played the 10 minute match to full time (0-0) and the World stored it (played 1, drawn 1); "Calculating your Rating" showed one point and "Matches Left 4". The Results menu's Next did not take a mouse click or key in this run; its 2 minute timer advanced it.

## Tier lookup (READ, 2026-10-27)

Read from the dump (0xa8a730 conversion, 0xb91260 rank flow, 0xb91090, 0x878550, screen setup 0x8f96a0).

- The conversion copies each `player_list` entry into a 0x88-byte row: `pid` +0, `rating` (entry +0x9c) +0xc, `oldrating` (+0xa0) +0x10, `rating_compe` (+0xa4) +0x1c, and +0x48 is the index of the entry's text at +0xa8 (`skill_level_old`) in a six-entry table (lengths 8, 7, 8, 12, 9, 9: BEGINNER, AMATEUR, STANDARD, PROFESSIONAL, TOPPLAYER, SUPERSTAR, the order of PES 2013's table); a text not in the table gives 0.
- The rank flow computes `d = rating - rating_compe` when `rating` is above `rating_compe`, else `d = rating`. The row's tier is 0xb91090(`d`) when `rating_compe` is above 0 and the skill index is not 0, else the skill index itself. 0xb91090: `d` up to 200 is 1, 400 is 2, 600 is 3, 800 is 4, 1000 is 5, above is 6.
- The screen keeps the tier at +0x30 of a 0x34-byte record and shows message 0x2040056 + tier for 0 to 5 (0x878550); 6 has no message.
- The run on 2026-10-24 sent `skill_level_old` `BEGINNER` and no `rating_compe`: the tier was the skill index, 0, and the subtitle was the raw "%s". The text of the six messages is not read (it lives in the game's text data), so whether message 0 is empty or "%s" itself is open.
- BUILT: the push now sends `skill_level_old` of at least `AMATEUR` and `rating_compe` equal to `rating` (`rating - 1000` above 1000), so the lookup returns 1 to 5 for any rating (3 at 500). CHOSEN values; the run should show a tier text instead of "%s".

PES 2015 and PES 2016 (READ, run 2026-10-28): the same settings file under `Documents\KONAMI\Pro Evolution Soccer 2015|2016`, the same magic, version and size, default flags `0x30`, bit 4 read at `0x58ce0a` (2015) and `0x58832a` (2016), the same engine tables, and the guest dialog tests button `0x1b` of a non-host pad (`0x97b3d0`, `0xa12491`). a local client-run script --game 2015|2016` writes the DirectInput-mode file; with it START on the second pad closed the dialog on both clients of both titles and a guest Quick Match was played to full time.
