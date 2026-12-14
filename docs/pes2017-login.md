# PES 2017 logs in

**Observed 2026-09-16**, from a retail client driven against this server. The
whole sequence, from the capture in `corpus/pes2017/`:

| # | Command | Context | What this server answers |
|---|---|---|---|
| 1 | `CMD_GET_SVRLIST` | GATE | `GATE`, `ACCOUNT`, `MENU`, all on 10000 |
| 2 | `CMD_GET_URLLIST` | GATE | seventeen urls, under `/pes2017` |
| 3 | `CMD_GET_SVRVERSION` | GATE | the extended version set |
| 4 | `CMD_GET_SVRTIME` | GATE | `date` |
| 5 | `CMD_GET_GLOBALINFOTITLELIST` | GATE | an empty announcement list |
| 6 | HTTP `POST //pes2017/auth/steam` | - | JSON, `result=NOERR` |
| 7 | `CMD_GET_CHALLENGECODE` | ACCOUNT | 32 hex characters |
| 8 | **`CMD_LOGIN`** | ACCOUNT | `NOERR` |
| 9 | `CMD_SEND_PSID` | ACCOUNT | `NOERR` |
| 10 | `CMD_GET_PLAYERLIST` | ACCOUNT | `player_count=0`, and **no list** |

After which the client settles into `CMD_SEND_HEARTBEAT` and shows **Create User
Data**, which is the first-run screen for an account with no profiles. That is
`MenuCreatingUserData` in `onlinelogin`.

What the client sends in `CMD_LOGIN` is worth recording, because it is more than
the older generations send: `username` (the Steam id in hex), `hash`,
`dp_file_list` naming its three data-pack `.cpk` files, `dp_file_list_num`,
`patch_version`, `dlc_version`, `sku` (`SKU_EU1`), `platform` (`PC`), `version`,
`package_type`, `registration_code`, `check_heartbeat` and `another`. This server
reads none of them and answers `NOERR`, which the client accepts.

## An empty list is not an empty answer

`CMD_GET_PLAYERLIST` with `player_data=[]` **kills the client**, several commands
after a login that looked like it worked, with no dialog and no fault. It took
the exit hook and the process's exception log together to see it at all:

    err:virtual:allocate_virtual_memory out of memory for allocation,
                                        base (nil) size 89560000
    dispatch_exception code=e06d7363 (C++ exception)
    ...
    RtlExitUserProcess called with code 0x3

2.15 GiB, a `std::bad_alloc` nothing catches, and `abort`. The SEH handler chain
names the frames it came through - `0x04572EDE` is the handler
`CmdGetPlayerlistResult::decode` pushes at `0x4050804`, and `0x0449BC83` is the
codec's, pushed at `0x3b84c1f`.

The generated decoders unpack a list field's value into a fresh object and walk
the result. Stopping a client at `0x4050c2d`, the moment after that unpack for
`player_data`, the object it got back has a **data pointer of `0x02be794f`** -
an address in the executable's own code. It is uninitialised, and the loop reads
records out of it until a string length comes back at two gigabytes.

**Absent is safe where empty is not**, because those decoders only touch keys the
reply actually carries: a missing key leaves the field at its default, which is
the empty list the server meant. So `pes_proto::kv2021` leaves an empty list out
of a MessagePack reply and writes the count beside it as zero.

This is the MessagePack generation only. A captured PES 2013 server sends the
empty list, and that is checked byte for byte in
the wire-reply-scoring test that excludes client-read commands via `READ_FROM_THE_CLIENT`, which is what caught the first
attempt at this fix being made generation-wide.

## Creating a player, and what `player_data` is for this title

`CMD_CREATE_PLAYER` carries `name` and is answered with a bare `NOERR`, but the
answer is not the whole job: the created player has to come back in
`CMD_GET_PLAYERLIST`. Leaving it out is not a missing feature, it is a loop. The
client creates a player, asks for the list, does not find it, and creates it
again - `CMD_SET_LANGUAGE`, `CMD_GET_PLAYERLIST`, `CMD_CREATE_PLAYER`, several
times a second, forever, with every reply `NOERR` and nothing in any log to say
what is wrong.

**And for this title `player_data` is one record, not a list.** A live PES 2021
server sends its lists as a MessagePack array of `bin` blobs, each holding a
record - `93 c4 55 ... c4 58 ... c4 55 ...` for `svrlist`, read straight out of
`corpus/pes2021/raw/gate-session-2026-09-14.jsonl`. PES 2017's generated decoder
for `CMD_GET_PLAYERLIST` does something else: it takes the `player_data` value's
own bytes, unpacks them, and walks the result with a 32-byte stride, which is
`msgpack_object_kv` - a map. Handed the array it unpacks the element pointer as
though it were the document, gets a null, and faults reading through it:

    Unhandled exception: page fault on read access to 0x00000000
                         in wow64 32-bit code (0x04050c60)

`0x04050c60` is `mov eax,[edi]`, the first instruction of that loop.

One record is all the command carries here, which the client's own first-run
screen agrees with: "Once created, User Data cannot be deleted or recreated."

With that, the client accepts the list, sets its language, reconnects, logs in
again, and sends `CMD_SET_CURRENTPLAYER` and `CMD_GET_PLAYERINFO` on the `MENU`
context.

## `CMD_GET_PLAYERINFO` is a different reply here

This server answers it in the 2010-2013 shape: flat fields, `div`, `point`,
`automatch_want`, and indexed keys like `desired_position[0]` and `teamLog[0]`.
PES 2017 reads none of that. Its vocabulary, at `0x223a4e0`, is

    msgid rqid result name xuid xuid_one manner disconnect_rate
    favoriteTeam favoritePlayer intro
    rankmatch_stats { division rating match_num win_num lose_num draw_num
                      contWin_num contWinMax_num goal lostGoal }
    rankmatch_teamLog
    regist_team_info { base_team_id team_name hometown nation_id label name
                       active_squad_power active_squad_level
                       cloud_squad_power cloud_squad_level }
    myclub_stats { ...the same ten... }
    myclub_coach_stats { ...the same ten... }

Nested records, not a flat map. Given the older shape the client faults inside
msgpack at `0x04370862`, again reading through a null.

**`manner` is the one that kills it, and it is not a number.** The decoder
compares that key at `0x408340a` and then unpacks the value's own bytes as a
nested document. Sent the integer 3, the client reads the two halves of its
64-bit value as a length and a pointer - three bytes at address zero - and
faults on `mov al,[edi]`, msgpack reading its first type byte. `hometown`,
inside `regist_team_info`, is unpacked the same way at `0x408442e`, so a string
is wrong there too, and so is an empty value of any kind: a zero-length one has
a null pointer as surely as an integer does.

Both are left out rather than guessed at. What either record contains is not
established - the vocabulary puts `disconnect_rate` next to `manner`, which may
well be inside it - and a key that is absent leaves the client's field at its
default while a key in the wrong shape kills the process.

The nested fields this reply does carry, whose names and types the vocabulary
settles, are `rankmatch_stats`, `myclub_stats`, `myclub_coach_stats` and
`regist_team_info`. With those the client accepts the reply and goes on to
`CMD_GET_GP_ACHIEVEMENT`, `CMD_GET_STORE_PRODUCT_LIST`, `CMD_SET_GP_ACHIEVEMENT`
and `CMD_GET_STORE_TRANSACTION_STATE`, then settles into heartbeats and reports
`CODE:KJHD145` - a new code, from the TCP side, and the next thing to read.

## Past login: achievements, and the next thing

`CMD_SET_GP_ACHIEVEMENT` answered `ERR_REFUSED` - the catalog's defined refusal
for a command nothing implements - shows `CODE:KJHD145`. No numeric suffix, so
the TCP side. The client reports its own achievement bits back and the reply
carries nothing but `result`, so a bare acknowledgement is the whole answer.

With that the whole TCP session is `NOERR`, twenty-five replies of it, and the
client reports `CODE:OEOW2_200` instead. The `_200` puts it on the HTTP side,
which is a different surface and a narrower problem.

It is the live-data endpoint. The client posts a form to
`//pes2017/livedata/LiveDataSetFlow`:

    msgid=CMD_GET_DLC_FILELIST&rqid=0&urltype=FLOW
    &file_type=LIVEDATA&region=REGION_ALL&pid=0

and this server answers MessagePack, because only `/auth/steam` was taught the
JSON dialect. **The dialect is the generation's, not that one endpoint's**: the
codec that parses these replies is the same one, and it parses format zero,
which is JSON. Every HTTP command reply this title gets should be JSON.

## The dialect is the generation's, not one endpoint's

`CODE:OEOW2_200` was the live-data endpoint answered in MessagePack, because
only `/auth/steam` had been taught JSON. There are two decoder families sharing
one command vocabulary, and which one runs depends on the transport rather than
the command:

- **Over the gate's TCP connection**, a reply is walked as MessagePack objects
  directly. `CmdGetPlayerlistResult::decode` at `0x40507ff` does this, which is
  why `player_data` has to be a record there and why `manner` is unpacked.
- **Over HTTP**, the codec parses the body into a variant tree first and the
  generated decoder looks its fields up in it.
  `CmdGetDlcFilelistResult::decode` at `0x40414af` reads `dlcfile_list` straight
  out of the tree at `this+0xb0`, with no nested unpack anywhere in it.

So an HTTP reply is JSON and its nesting is ordinary JSON nesting: a list is an
array of objects, not an array of blobs each holding its own document.
`pes_proto::kv_json` writes it, and every HTTP command reply goes through one
place that picks the dialect from the caller.

With that the client reports **"There are currently no updates via Live
Update."** - its own words for the reply it was sent, not an error code.

## `CMD_GET_SERVER_ENV`: seven fields are text here and numbers there

A recorded session sends every field of this reply as a number, which is in
`corpus/pes2021/reference/online-menu-session.txt`. PES 2017 reads seven of them
as text and converts them itself, so a number leaves its string empty and the
client faults in the C runtime:

    page fault on read access to 0x00000000 in wow64 32-bit code (0x7a611fcc)
    EAX:0000000a  ESI:00000000

`eax` is the base and `esi` is the string: `strtol(NULL, _, 10)`. The frame above
it is `CmdGetServerEnvResult::decode`.

The seven were read out of the decoder in one pass rather than found one at a
time, which is the difference between one client run and seven. Every call to
the string-to-number helper at `0x2bf0f8f` inside that function is guarded by one
of these keys:

    manner_warning_at_login   manner_warning_at_result   proto_opt
    max_division              ps3_use_http_only          is_revision_check
    is_check_myclub_level

Only their type changes; the values stay what this server meant, because the
client converts them back. With that the client goes on through
`CMD_GET_MATCH_ANALYZE_ENV`, `CMD_GET_MANNER_WARN`,
`CMD_GET_PRIVATEINFOTITLELIST`, `CMD_GET_DMM_NOTIFICATION` and
`CMD_GET_DMM_ONLINE_NEWS`, and starts loading its online mode.
