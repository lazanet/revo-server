# The PES 2021 gate sequence, as observed and as served

What a retail PES 2021 client does between launching and its Terms of Use
screen, every field of it taken from traffic rather than from description. Two
sources, and they agree: `corpus/pes2021/raw/gate-session-2026-09-14.jsonl` is a
client talking to a recorded session, and the rest is this project's own
server answering the same client.

Nothing past the Terms of Use screen is in here, because nothing past it has
been reached.

## The transport, bottom to top

```text
XOR (key 5b 9f 2e 64, restarting each frame)
  8-byte header: id 0x0060, body length, per-connection counter
  16-byte MD5 over header + encrypted body
  Blowfish-ECB, the 56-byte key that ships in the 2010-2013 clients
    4-byte stored length, 4-byte inflated length, 1-byte flag
    MessagePack map, deflated when the flag says 1
```

Every layer of that is checked byte-for-byte in
`crates/pes-proto/tests/pes2021_capture.rs`. The framing is identical to
PES 2013's; the body is not, and `pes_proto::kv2021` is the difference.

Two details that cost real time to find:

- **The two inner lengths differ when the payload is deflated.** PES 2013's are
  always equal and `kv::unwrap_body` rejects a body where they are not, which is
  what refused the first frame a client ever sent this server.
- **List entries are `bin` blobs**, each holding a MessagePack map of its own,
  rather than maps written inline. `svrlist` decodes to nothing until that is
  handled, and no source mentions it.

## The commands, in order

Every one is `msgid` on the wire, renamed to `msg` at the codec boundary so the
handlers written for the older titles work unchanged.

| # | Command | What the reply must carry |
|---|---|---|
| 1 | `CMD_GET_SVRLIST` | `server_num`, and `svrlist` naming `GATE`, `ACCOUNT` and `MENU` **on one port** |
| 2 | `CMD_GET_URLLIST` | `url_num`, and `ulist` of seventeen `{type, url}` entries |
| 3 | `CMD_GET_SVRVERSION` | four version fields plus six the older titles never ask for |
| 4 | `CMD_GET_SVRTIME` | `date`, Unix seconds |
| 5 | `CMD_GET_EULA_NATION_LIST` | `nation_list_num`, and `nation_list` of `{has_area, name, nation_code, privacy_kind}` |
| 6 | `CMD_GET_EULA_NATION_CODE` | `nation_code`, `area_code` |
| 7 | `CMD_DISCONNECT` | the client sends `logoutstat="MOV"` and moves on |

The client sends its own `patch_version` and `dlc_version` in several of these.
A recorded session answers with the same strings, so a deployment claiming a
different build is claiming one the player does not have.

### Three ways to fail this silently

Each of these was hit, and none produced an error the client showed:

1. **Refusing the nation commands.** Reported as `C_JTMY_0096` several screens
   later.
2. **Naming the services on separate ports, or adding `svrname`.** The 2021
   entry carries neither; the client is sent to ports that answer nothing.
3. **Storing a reply that a recorded session would deflate.** Above roughly 512 bytes
   the client simply stops asking. No error, no disconnect, no log line
   anywhere. This is the failure mode `CONTRIBUTING.md` warns about (silence), in its purest
   form.

## What is not the protocol

- **The info file is not on the critical path.** `info.service.konami.net` is
  fetched only when the gate cannot be reached; it carries the outage notice
  Konami still serves. A client whose gate answers never asks for it. Several
  hours went into the opposite belief.
- **Region selection never reaches the server.** Choosing a country produces no
  gate traffic at all, so nothing is stored and the client asks again next
  launch.
- **The EULA is a browser document.** The client hands the `EULA_PES` url to the
  Steam overlay, which fetches it with a `Valve Steam GameOverlay` user agent
  and then asks for `/favicon.ico`. Those endpoints serve HTML to a browser, not
  data to the game.

## What this server does with it

| Piece | Where |
|---|---|
| Framing and body codec | `pes_proto::kv2021` |
| Which encoding a title uses | `pes_era_keyvalue::envelope::BodyFormat` |
| All three contexts on one listener | `pes_era_keyvalue::pes2021` |
| Nation list | `pes_era_keyvalue::eula` |
| Versions and URL list | `pes_era_keyvalue::gateinfo` |
| The HTTP endpoints | `pes_service_gate::assets` |

## What is left

The Terms of Use screen is the last one reached. Past it the client is expected
to reconnect for `ACCOUNT` and log in, and none of that has been observed, so
none of it is built: guessing at the shape of a login reply is the thing this
project's method exists to avoid.

`ACCOUNT` is served on the gate's listener already, so when a client does send
those commands they reach a handler rather than a closed port, and anything no
handler claims is named in the log rather than silently refused.

## The same shape, one title earlier

PES 2017 is on the same naming plan and the same dead infrastructure
(observed, from `PES2017.exe`'s own strings and a DNS check on 2026-09-15):

| Hostname | Resolves today |
|---|---|
| `pes17-pc-gate.cs.konami.net` | no |
| `pes17-pc-stun.cs.konami.net` | no |
| `ntl.service.konami.net/ntl/api/` | yes, shared corporate infrastructure |
| `info.service.konami.net/` | yes |

The pattern across three titles is `pes<year>-<platform>-gate.cs.konami.net`,
which is what the PES 2018 effort on a public forum reports as well. A title's gate
hostname is therefore predictable, and its being NXDOMAIN is what a client
hangs on.

`tools/dnshook/` was built for both bitnesses and only the 64-bit half had ever
run against a game. The 32-bit build loads into PES 2017 and patches 88 import
slots, so the one source tree really does cover both generations.

What PES 2017 sends is in `docs/pes2017-boot-sequence.md` and
`docs/pes2017-login.md`.

## Going online: what a client asks after the menu

Everything above is the boot handshake, which a client performs before it draws
its main menu. Choosing an online mode starts a second sequence, and this one
was drawn out of a real client by driving it into Friendly Match Lobby:

1. A country/region picker, populated from `CMD_GET_EULA_NATION_LIST`.
2. A second Terms of Use dialog, separate from the one at first boot, with
   three documents fetched over HTTP: the `EULA_PES`, `EULA_MYCLUB` and
   `EULA_PRIVACY_POLICY` urls from `CMD_GET_URLLIST`.
3. A POST to the `AUTH_STEAM` url carrying `msgid`, `rqid`, `urltype`,
   `ticket`, `steamid` and `package_type`.
4. `CMD_GET_CHALLENGECODE` on `svrtype="ACCOUNT"`.

Each of the last two produced an error dialog until it was answered correctly,
and the error codes are how each was found.

### The authentication reply is MessagePack, not a form

The request is form-encoded, so answering in kind is the obvious guess and it
is wrong. A form-encoded reply gets a 200 from the HTTP layer and then
`C_GKCC_0008_200` from the client. A recorded session answers with bare MessagePack
under `application/octet-stream`: a three-entry map of `msgid`, `rqid` and
`result`, 41 bytes for a `CMD_AUTH_STEAM` request, with `rqid` an integer
rather than the string the form spelled it as. No inner header - the
stored/inflated/flag prefix belongs to the TCP framing and not to this.

### The error codes name their own HTTP status

`C_GKCC_0008_200` and `QIMJ_0010_200` both end in the status that arrived. A
`_200` therefore means the transport worked and the body did not, which is a
much narrower thing to debug than "unexpected problem". A code with no numeric
suffix, such as `C_DQKP_0096`, came from the TCP side instead.

### `CMD_GET_CHALLENGECODE`

The first command a client sends the account context. Refusing it stops the
client dead at `C_DQKP_0096`. A recorded session answers with `challenge_code`, 32
uppercase hex characters, and sends the same constant every time. What the
client does with the value is not established and nothing here verifies a
response to it.

## Facts from probing a recorded session directly

`crates/pes-proxy/src/bin/probe-pes2021.rs` speaks this project's own codec to a
running PES 2021 server. It answering at all is the first end-to-end
confirmation that `Framing::PES2021` is right: XOR key, header, digest,
Blowfish, inner header and MessagePack all have to be correct together before a
single reply decodes, and they are.

Two details worth recording because no decompile would show them:

- `CMD_GET_GLOBALINFOTITLELIST` returns the menu's announcements as
  `announce_info_list`, counted by a field spelled **`annnounce_info_list_num`**
  with three n's. The typo is Konami's and a client presumably reads it
  verbatim, so a server has to reproduce it.
- Each announcement carries `announce_id`, `announce_type`, `date`, `event_id`,
  `evoked_text`, `popup_type`, `priority`, `title` and `weekly_info_type`.

## What the client needs after login

Recorded on 2026-09-15 with this project's own DNS hook and recording proxy,
driving a real client, which is the strongest kind of evidence available and the
thing the whole hook exists for.

The gate exchange is the same one this server already answers. The difference
is what happens after login: the client posts to the `FLOW` url from
`CMD_GET_URLLIST` and only then considers itself online.

```
POST //livedata/LiveDataSetFlow HTTP/1.0
Content-Type: application/x-www-form-urlencoded

msgid=CMD_GET_DLC_FILELIST&rqid=0&urltype=FLOW&file_type=LIVEDATA&region=REGION_ALL&pid=0
```

The reply is MessagePack under `application/octet-stream`, the same encoding as
the Steam authentication endpoint, and carries:

| Field | Observed value | What it is |
|---|---|---|
| `msgid` | `CMD_GET_DLC_FILELIST` | echoed |
| `result` | `NOERR` | |
| `flow`, `urltype` | `LiveDataSetFlow` | the endpoint's own name, echoed twice |
| `ok` | true | |
| **`status`** | **`online`** | what the client reads to decide the service is up |
| **`maintenance`** | **false** | the other half of the same decision |
| `no_update`, `update_required` | false, true | whether there is anything to download |
| `live_update_status` | `update_available` | |
| `game_version`, `display_version`, `exe_version` | `1.07.02` | |
| `data_pack_version`, `data_pack_number` | `DP07`, `7.00` | |
| `server_env_mode` | `ok` | |
| `dlcfile_list` + `_count` | one entry, 4.2MB | a name, size, url, sha256, dlc_version |
| `variation_file_list` + `_count` | sixteen entries | same shape |
| `extra_file_list` + `_count` | empty, 0 | |

The client then GETs every url in those lists and shows "Downloading new data
assets" while it does. With the lists served it reaches the main menu online.

**This is why `VMEO_0006` appeared with no network traffic at all.** Answering
the flow with `{}`, as this server did, leaves the client with no `status` and
no `maintenance`, and it decides the service is unavailable without asking
anything further. No amount of work on the gate could have fixed that, and
several client launches were spent looking there.

A server with no live data of its own answers the same shape with `no_update`
set, `update_required` clear and all three lists empty. Each count is written
beside its list, because a count without a list is the shape that crashes this
client elsewhere.

### Not copied

The recorded reply also echoes the request back under `query`, `form` and
`decoded_request`, and carries a custom header with a `-LiveData-Response-Mode`
suffix. Those are debugging instrumentation
rather than anything the client reads, and nothing here reproduces them.

## The whole sequence to an online main menu

`corpus/pes2021/reference/online-menu-session.txt` is a real client reaching a
real online menu, decoded. Every command below is answered on the account
context after login, in this order, and this server answers four of them.

| Command | What the reply carries |
|---|---|
| `CMD_LOGIN` | `result` and **nothing else** |
| `CMD_CREATE_PLAYER` | `result` |
| `CMD_SET_LANGUAGE` | `result` |
| `CMD_GET_PLAYER_DATA` | `has_data="YES"`, `pid`, `pname` |
| `CMD_SET_CURRENTPLAYER` | `current_player_id`, `player_id`, `playerid`, all the same number |
| `CMD_GET_STORE_PRODUCT_LIST` | `product_list` + `_num`, empty |
| `CMD_GET_GP_ACHIEVEMENT` | `all_achievement_bit_array` (empty), `all_gp`, `pes_point` |
| `CMD_GET_STORE_TRANSACTION_STATE` | `state`, `transaction_id`, `product_id`, and more, all empty or zero |
| `CMD_GET_SERVER_ENV` | the client's own tuning: ping thresholds, timeouts, retry seconds |
| `CMD_GET_GAME_TEAM_LIST` | `team_list` + `_num`, empty |
| `CMD_GET_MANNER_WARN` | `warn_kind=0` |
| `CMD_GET_MATCH_ANALYZE_ENV` | six zeroed match-analysis fields |
| `CMD_GET_GLOBALINFOTITLELIST` | the announcements, three of them |
| `CMD_GET_INFOBODY` | one announcement's HTML body, fetched per announcement |
| `CMD_GET_PRIVATEINFOTITLELIST` | `result` |
| `CMD_GET_DMM_NOTIFICATION` | `result` |
| `CMD_GET_DMM_PLAYERINFO` | `is_present_inbox=0` |
| `CMD_SEND_IPANDPORT_NTL` | the client reporting its own address |

Three things in that table are worth stating separately, because each is a
shape this project got wrong by reasoning about it:

- **`CMD_LOGIN` carries only `result`.** This server adds
  `account_first_login`, a field named in a PES 2010 decompile. The recorded session
  does not send it.
- **Every list is sent with its count, and empty lists are sent as empty
  lists.** `product_list`/`product_list_num`, `team_list`/`team_list_num`,
  `all_achievement_bit_array`. None is omitted.
- **`has_data` is the text `"YES"`.** Not a number, not a boolean.


## What triggers VMEO_0006

`VMEO_0006` is a **maintenance flag**, and the dialog says so in as many words:
"The server may be undergoing maintenance or you may be using incorrect network
settings."

The client reads it from the live-data flow. A recorded session answers
`CMD_GET_DLC_FILELIST` with `ok`, `no_update`, `update_required` and
`maintenance` as MessagePack **booleans**, `0xc2` and `0xc3`. This server sent
integers. A client given an integer where it expects `maintenance` treats the
service as under maintenance and refuses every online mode without contacting
anything again, which is why the failure came with no network traffic at all.

Three other things were tested and are **not** the trigger:

- the maintenance-notice file at `info.service.konami.net`, whose content
  changes only the dialog: a body is shown as a notice, a 404 gives
  `VMEO_0006`, and a refused connection - which is what the recorded session's own
  clients get - gives no dialog;
- whether live data is served or the client is told there is none;
- whether the server echoes back the live-data version the client reports.

### Why no capture showed it

This project's codec folded MessagePack booleans into integers on the way in,
so every capture decoded here rendered `maintenance` as `0` and the distinction
was invisible. `KvValue::Bool` exists now and `to_payload` renders it as a word.
That is the second time a type rather than a name has been the whole problem;
`has_data` is the text `"YES"` for the same kind of reason.
