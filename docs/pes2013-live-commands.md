# PES 2013: which of the client's commands it actually uses

Read statically from a dump of the running client, 2026-09-26. The client's
command-kind table names every command it could send; many appear nowhere
else in its code and are never sent. One section per area.

## Communities

## PES 2013 community commands, read from the client

Source: `pes13-online.bin` (dump of the running retail client, base 0x400000).
Every address is the client's. OBSERVED = read from code in the dump.
INFERRED = a reading of what the code implies that was not checked any further.

### 1. The main finding: 22 of the 28 target commands are never sent by this client

For every target name I searched the whole image (dump and heap dump) for the
string and for every 4-byte reference to it. OBSERVED:

| name | copies of the string | references |
|---|---|---|
| CMD_SET_CURRENT_COMMU | 0x140d2a0 (+ error-table copies) | `push` at 0x562b63 |
| CMD_RESET_CURRENT_COMMU | 0x140d2b8 | `push` at 0x562bfb |
| CMD_SET_COMMU_OPTION | 0x140d374 | `push` at 0x562fb9 |
| CMD_SET_COMMU_MATCHINFO | 0x143a16c, 0x143266c | 0x689c70 (post-match unit), 0x6470a8 (in-match poster) |
| CMD_JOIN_COMMU_MODE | 0x140f898 | `push` at 0x57cf2e |
| CMD_LEAVE_COMMU_MODE | 0x140f8d4 | `push` at 0x57d15e |
| SET_COMMU_TEAM, SET_COMMU_LEAGUE_OPTION, CREATE/END/JOIN/LEAVE_COMMU_LEAGUE, ENTRY_COMMU_LEAGUECELL, DEL_COMMU_LEAGUEMEMBER, JOIN/LEAVE_COMMU_VERSUS, APPLY/REPLY_COMMU_MATCH, APPLY/REPLY_COMMU_VERSUSMATCH, CANCEL_COMMU_MATCH, CANCEL_COMMU_VERSUSMATCH | one copy each, 0x141dc58..0x141e28c | **only** the kind table (`0x15e07c8`, SENDRECV list) |
| WATCH_COMMU_MATCH, WATCH_COMMU_MATCH_WAITING, WATCH_COMMU_VERSUSMATCH_WAITING | 0x141edcc/0x141ede4/0x141ee04 | only the kind table (`0x15e1070`, WATCH list) |
| REQWATCHL_COMMU_ROOMLIST, _MATCHLIST, _PLAYABLEMATCHLIST, _PLAYABLEVERSUSMATCHLIST, _COMPEMEMBERLIST | one each | only the kind table (`0x15e1250`, REQWATCHL list) |

The kind table is reached only from `FUN_005af9e0` at 0x5afc2d/0x5afc3b, which
looks a name up after a caller has supplied it. Nothing references the table's
individual entries (0x15e0b90, 0x15e0d18, 0x15e10d8, 0x15e1288, ... all have no
references), and nothing builds a command name from pieces (no `COMMU_LEAGUE`,
`APPLY_COMMU`, `COMMU_VERSUS` substrings outside the kind table, apart from
unrelated enum strings at 0x1500c20/0x1501920). None of these commands has an
entry in the error table at 0x14170e0 either, while all six live ones do.
`CMD_REQWATCHL_ROOMPLAYERLIST` has the same shape (kind table only), and it is
known that this client uses `_NTL` instead, which shows the kind table is a
shared library vocabulary and not a list of what this title sends.

**Consequence (INFERRED, strongly):** the server does not need handlers for the
league, versus, apply/reply, or `WATCH_COMMU_*`/`REQWATCHL_COMMU_*` commands for
PES 2013. The client never sends them and never registers a handle waiting for
them, so a push under those names would be offered to no handle and dropped.
Refusing them is harmless. Community matches in PES 2013 go through the
**session service** (section 4) instead.

### 2. The six live commands

Handle offsets are relative to the community service object (`FUN_00541460(0)`),
with 0x8c bytes per handle. Every builder begins `FUN_00561150()` and, if the
debug flag `svc+0x20711` is set, answers itself from a dummy (`FUN_005671c0` ->
`FUN_0056xxxx`) without sending anything. The value types come from which setter
is called: `FUN_00589740(key, char*, 1)` sets a text field, and `FUN_005897a0` and
`FUN_00589780` set a number field.

Result helpers, OBSERVED:
- `FUN_0059a770(svc, handle, errslot)` reads `result`. If the field is present
  and not `NOERR` (compared on 5 characters), it raises the error dialog through
  `FUN_0059a090` with the given slot and returns nonzero. A missing `result`
  counts as success.
- `FUN_0059a880(svc, handle, errslot, out)` waits for the handle, calls the
  helper above, and stores `*out = (no error)`.

#### CMD_SET_CURRENT_COMMU (SENDRECV)
- Builder `FUN_00562af0`, handle `svc+0x63a4`. Request: `commu_id` number (u32,
  the argument). It also stores the argument at `svc+0x20494` before sending. OBSERVED.
- Reply consumer `0x561620`: `FUN_0059a880(svc, +0x63a4, 8, +0x642c)`. It reads
  `result` and nothing else. OBSERVED.
- Sent by the community-select scene: `FUN_0056e670(2)`, called at 0x56f62a
  through a state jump table, and by `FUN_0056e840` (sub-state 6 -> 2 after a
  dialog). The id is the scene's `+0x2940`, the entry chosen from the
  `GET_JOINEDCOMMULIST` `clist`. OBSERVED.
- On success (0x56ec7e, getter `0x561650` = the byte at `+0x642c`), the scene
  copies its `+0x2940` to `svc+0x20494` (the current community) and `+0x2948`
  and `+0x294c` to `svc+0x2049c...`. On failure the error dialog is shown with
  slot 8. OBSERVED.
- Server: reply `result=NOERR`; remember the player's current community. Later
  commands in the community menu use it: `GET_COMMU_TOTALRESULT` is sent with
  `svc+0x20494` at 0x53f3e6, and `SET_COMMU_OPTION` does not carry a usable id
  (see below). Errors from the client's table: ERR_COMMUNOTEXIST,
  ERR_NOTJOINEDCOMMU, ERR_DATABASE. No push.

#### CMD_RESET_CURRENT_COMMU (SENDRECV)
- Builder `FUN_00562bb0`, handle `+0x6430`. It sends no fields. OBSERVED.
- Reply `0x561680`: `FUN_0059a880(svc, +0x6430, 9, +0x64b8)`. It reads `result`
  only. OBSERVED.
- Sent from the community top-menu scene (vtable 0x140ad38, ctor 0x5403a0): at
  0x53f3fe in its request dispatcher, and at 0x540d52/0x540d80 (sub-states 6/7,
  which then tear down the child at `+0x1a8` and change scene). The reply is read
  at 0x53f4a7. INFERRED: sent when the player leaves or switches community.
- Server: `result=NOERR`; clear the current community. Errors: ERR_COMMUNOTEXIST,
  ERR_NOTJOINEDCOMMU, ERR_PLAYERNOTINCOMMU, ERR_DATABASE.

#### CMD_SET_COMMU_OPTION (SENDRECV)
- Builder `FUN_00562ef0(id, form*)`, handle `+0x67dc`. OBSERVED at instruction
  level (0x562f49..0x562fb3), in this order:
  - `commu_id` **text** = `form+4`. In `CMD_CREATE_COMMU` (`FUN_00562600`) the
    same offset is sent as `commu_name`, so the value is the community's name,
    not its number (INFERRED from the shared layout). The numeric `id` argument
    is used only on the dummy path.
  - `commu_description` text = `form+0xec`
  - `password` text = `form+0x59` if `form+0x58 == 1`, otherwise `""`
  - `commu_card_open_level` text, enum table 6: `MEMBER_ALL` | `OWNER_ONLY` | `CLOSED`
- Reply `0x561750`: `FUN_0059a770(svc, +0x67dc, 0xc)`, then stores success at
  `+0x6864`. It reads `result` only. OBSERVED.
- Caller: 0x56b670 (the community settings edit scene).
- Server: apply the settings to the player's **current** community, and do not
  parse `commu_id` as a number. It must be the owner, or refuse with
  ERR_NOTCOMMUOWNER (also ERR_COMMUNOTEXIST, ERR_NGWORD). A later
  `GET_COMMU_INFO` should return the new description, password flag and open
  level. No push.

#### CMD_JOIN_COMMU_MODE / CMD_LEAVE_COMMU_MODE (SENDRECV)
- Each is its own command object (inline template): vtables 0x140f8ac and
  0x140f8ec, ctors 0x57cd90 and 0x57cfc0, step functions `FUN_0057cef0` and
  `FUN_0057d120` (slot +0x10), error test slot +0x14 = `FUN_00589860`. No fields.
  The reply lands at `this+0xf8`. State 2 waits, calls `FUN_00589650` (result !=
  NOERR), and finishes regardless. OBSERVED.
- Owned by the community top-menu scene (vtable 0x140ad38) at `+0x2d4` and
  `+0x454`, both built in its ctor 0x5403a0 (0x54040f, 0x54041f).
  - JOIN: scene state 1 (0x540f90), driven by `FUN_0057c020(+0x2d4, 1, 0, 1)` as
    soon as the community mode opens. Afterwards it runs a local data-version
    check (`FUN_005402b0`, not network related), then dispatches on the entry
    reason `+0x188` to 0x53f690/0x53f6f0/0x53f720/0x53f750. OBSERVED.
  - LEAVE: 0x541085, `FUN_0057c020(+0x454, 1, 0, 0)` on exiting the mode, then
    goes to scene 0x112. OBSERVED.
- Server: `result=NOERR` echoing `rqid` and `msg`. Errors: ERR_DATABASE only. No
  state required (INFERRED: a presence flag at most). No push.

#### CMD_SET_COMMU_MATCHINFO (SENDRECV)
- Two senders, both with six **number** fields in this order:
  `possession_average_h`, `shot_h`, `suffer_shot_h`, `possession_average_a`,
  `shot_a`, `suffer_shot_a`. OBSERVED.
  - In-match event 12 in the 0x6460f0 machine (0x646ff5..0x6470ac). It is guarded
    by `FUN_00645450`, which is true when `[[0x16e98f8]]` is 5, 7, 8 or 9
    (INFERRED: the community match modes). The values come from the event record
    (+4..+0x18). Already listed in `docs/pes2013-in-match.md`.
  - Post-match unit `FUN_00689a90` state 7, values from `[0x16e98dc]+0x3c08..+0x3c1c`,
    only if `[0x16e98dc] != 0`.
- Reply: state 8 / state 2 wait, then `FUN_00589650` (result only). OBSERVED.
- Server: `result=NOERR`. Record the stats against the room's match for
  community statistics (INFERRED). Errors: ERR_COMMUNOTEXIST, ERR_NOTJOINEDCOMMU,
  ERR_PLAYERNOTINCOMMU, ERR_ROOMSTATNOTMATCH, ERR_INVALIDARG, ERR_DATABASE. The
  presence of ERR_ROOMSTATNOTMATCH means the server checks this against the room
  state (INFERRED). No push.

### 3. The dead commands, one line each

SET_COMMU_TEAM, SET_COMMU_LEAGUE_OPTION, CREATE_COMMU_LEAGUE, END_COMMU_LEAGUE,
JOIN_COMMU_LEAGUE, LEAVE_COMMU_LEAGUE, ENTRY_COMMU_LEAGUECELL,
DEL_COMMU_LEAGUEMEMBER, JOIN_COMMU_VERSUS, LEAVE_COMMU_VERSUS,
APPLY_COMMU_MATCH, REPLY_COMMU_MATCH, APPLY_COMMU_VERSUSMATCH,
REPLY_COMMU_VERSUSMATCH: no builder, no reply consumer, never sent. The only
thing left in the image is the kind (SENDRECV).
WATCH_COMMU_MATCH, _MATCH_WAITING, _VERSUSMATCH_WAITING: WATCH kind, never
registered. REQWATCHL_COMMU_*: the only surviving evidence is the descriptors
already in `command-kinds.txt`, and none is ever requested. So there is no apply
-> reply -> room flow in this client, and no league flow to implement. The
league lists (`GET_COMMU_LEAGUELIST` and the rest) should be checked the same way
before anyone implements them.

Re-read 2026-10-02 for the gap report: the same holds for every name in the
row above and for `CMD_GET_COMMU_RANKING` (string `0x141e02c`, kind-table entry
`0x15e0ca8`, no other reference). `crates/pes-era-keyvalue/tests/gap_report.rs`
lists them as `PES2013_NOT_SENT`.

### 3a. Versus results over HTTP (`COMMU_STATS`)

Both commands are HTTP (`urltype="COMMU_STATS"`), served by
`crates/pes-era-keyvalue/src/pes2013_commu_stats.rs`. OBSERVED:

- `CMD_GET_COMMU_MEMBERSRESULTSLIST_VS`: builder `0x565590`, handle
  `svc+0x1d528`, sends `commu_id` (current community), `pid` (own, via
  `0x54cff0`), `stats_pid` (argument), all numbers. Sent by the community
  ranking scene, request `0x577b50` mode 1 (`stats_pid` = scene `+0x3a74`),
  poll `0x577c00`. Reply: `0x59a770` (result, slot 0x1d), then `0x565640`:
  `stats_num` (u32, refused above 100) and `stats_list` through `0x5a70a0`.
- `CMD_GET_COMMU_MEMBERSRESULTS_VS`: live builder `0x61be90` (callers
  `0x5d5e40`, `0x5d79d2`, in the session scene; object from `0x5d7db0`),
  sends `oppo_pid` (scene `+0x20c`) and `pid` (own). Reply `0x61bf00`:
  `result` must be NOERR, then `stats` through `0x5a70a0` with count 1. A
  second builder `0x563280` (`commu_id`, `oppo_pid`, `uri`) and its reader
  `0x563330` (the long `0x59deb0` record: counts, averages, `score_get`,
  `score_lost`, `shot`, `suffer_shot` each `{total_count, average}`) have no
  caller and no reference.
- Element reader `0x5a70a0`: `pid` (uint32), `name` (text, 96 bytes kept),
  then `stats` through `0x5a33c0` with count 1, so `stats[0]` holds
  `win_count`, `draw_count`, `lose_count` (uint32).

### 4. How community members actually play: the session service

This is the path PES 2013 uses. Everything here is OBSERVED unless marked
otherwise. It was read to answer the flow question and is not exhaustive.

The service is at `[0x16e98c8]+0x264`, the same singleton the in-match docs use.
It holds 19 request slots at `svc+0x58+4*i`, each created by `FUN_00558b90(i)`
with its name from `FUN_005567c0` (table built at 0x5567c0):

    0 GET_JOINEDCOMMULIST   1 GET_WIDGET_PLAYEDUSERLIST  2 GET_COMMU_MEMBERLIST
    3 GET_FRIENDLIST        4 GET_FRIEND_PES_INFO        5 JOIN_SESSION
    6 JOIN_INVITEDSESSION   7 LEAVE_ROOM                 8 START_SESSION
    9 ENTRY_GAME           10 WATCH_START_SESSION       11 WATCH_ROOMSTATE_SESSION
   12 REQWATCHL_ROOMPLAYERLIST_SESSION  13 READY_START_SESSION
   14 WATCH_READY_START_SESSION  15 SEND_NOTICE  16 WATCH_NOTICE
   17 SEND_TEXTCHAT         18 WATCH_TEXTCHAT

Enum tables (`FUN_010f9780(idx, v)`; pointers at 0x16908f8, counts at 0x1501a58):
- 0x5c session_kind: `COMMU_SESSION`, `FRIEND_SESSION`
- 0x5d session_category: `FREE_MATCH_1VS1`, `TEAM_FREE_MATCH`, `TEAM_RANK_MATCH`
- 0x56 event: `OwnerChanged`, `AppointOwner`, `Kicked`, `StateChanged`
- 0x5e state: `SESSION_MENU_WAITING`, `ROOM_MENU_WAITING`, `SETENV`, `GAME`,
  `RESULT`, `DISCONWAIT`, `RESULTWAIT`, `FORFEITEDGAME`

The flow:

1. **The host opens a session.** `CMD_JOIN_SESSION`, builder `FUN_00557e00`
   (slot +0x6c), called from 0x538e60. Fields:
   - `session_kind` = `TEAM_RANK_MATCH` (arg2 == 2), `TEAM_FREE_MATCH`
     (arg2 == 3), else `FREE_MATCH_1VS1`
   - `session_category` = `FRIEND_SESSION` if arg1 == 3, else `COMMU_SESSION`
     (corrected 2026-10-02: an earlier version of this list had the two
     names swapped; the push order at `0x557ef5`/`0x557f0b` settles it, see
     "Session rooms, read 2026-10-02")
   - `commu_id` number, 0 when the mode is 3 (friend)

   Reply `FUN_00556a20`: `result == NOERR`, then **`room_id`** and
   **`owner_pid`**, both u32 through `FUN_00589250`. Both are required, or the
   reply is treated as failed. On success the client registers
   `WATCH_START_SESSION` (0x5583a0, slot +0x80) and `WATCH_ROOMSTATE_SESSION`
   (0x558400, slot +0x84), then moves to state 3. Errors: ERR_ALREADYINROOM,
   ERR_ROOMISFULL, ERR_ROOMNOTFOUND, ERR_ROOMSTATNOTMATCH, ERR_DATABASE.
   INFERRED: the server creates, or matches into, a session room keyed by
   (kind, category, commu_id).
2. **The member list for inviting.** `CMD_GET_COMMU_MEMBERLIST` from this service
   (`FUN_00557c70`, slot +0x60) sends `commu_id` number. Reply: `member_list_num`
   (`FUN_005569b0`). The parser around 0x55a4a2 reads `member_list_num`,
   `member_list`, and per entry `pid`, `name`, `contribution_prize`,
   `team_match_nice_num`, `is_login` (== `YES`). Field names OBSERVED, types not
   read.
3. **The invitation is a notice.** `CMD_SEND_NOTICE` (`FUN_00559d30`, slot +0x94,
   called from 0x538786) sends `pid_list_num`, `pid_list` (written raw by
   `0x5880f0` as `"[" <pid> "]"`) and `data`, `YES` or `NO` (corrected
   2026-10-04: the bracketed text is `pid_list`, not part of `data`). Its
   reply reader (`0x5572b0`) reads `result` alone against `NOERR` (`0x589640`);
   anything else goes to the session's error (`0x556ba0`). The receiver's
   `CMD_WATCH_NOTICE` parser (`FUN_00557630`, slot +0x98) reads `data` and sets a
   flag if it equals `YES`. How an invitation turns into a join on the receiving
   side is only partly found. `FUN_00539050` consumes a type-10 record from
   `0x19ecc08` (via `FUN_0123b850`) carrying room id at +0x18, category at +0x20
   and commu id at +0x24. The code that writes type 10 into that record was not
   located (the only setter call, 0x538a1d, writes type 11). **OPEN.**
4. **The invitee joins.** `CMD_JOIN_INVITEDSESSION` (`FUN_00557fe0`, slot +0x70)
   sends `pid` (own) and `room_id` (numbers). Reply `FUN_00556fa0`:
   `session_kind` text, `session_category` text, `owner_pid` u32, all three
   required. Errors: ERR_ALREADYINROOM, ERR_ROOMISFULL, ERR_ROOMNOTFOUND,
   ERR_ROOMSTATNOTMATCH, ERR_TOOMANYMEMBERS, ERR_DIFFDCVERSION, ERR_INVALIDARG,
   ERR_DATABASE. After it, 0x539130 runs `FUN_00535640`, which sends
   `REQWATCHL_ROOMPLAYERLIST_SESSION` with `room_id` (`FUN_00558460`, slot +0x88).
5. **Room roster.** The `REQWATCHL_ROOMPLAYERLIST_SESSION` list parser around
   0x55aa31 reads `roomplayer_list_num`, `roomplayer_list`, and per player `pid`,
   `name`, `room_player_id`, `host_addr`, `reflexive_addr`, `relayed_addr`,
   `ntl_nat_type`, `nickname_id`, `contribution_prize`, `team_match_nice_num`,
   `evaluation_average`, `stats`, `game_entry_no`, `is_team_data_load`, `side`
   (`HOME`...). Names OBSERVED, types not read. INFERRED: the same NTL fields as
   `ROOMPLAYERLIST_NTL`.
6. **Room state pushes.** `CMD_WATCH_ROOMSTATE_SESSION`, parser `FUN_00557390`
   (slot +0x84): `result` NOERR, `event` text (enum 0x56). For `OwnerChanged` it
   reads `owner_pid`; for `StateChanged` it reads `state` text (enum 0x5e).
7. **Starting.** `CMD_READY_START_SESSION` (`FUN_005582b0`, slot +0x8c) sends
   `pid` (own). `CMD_START_SESSION` (0x558130, slot +0x78) sends no fields;
   errors ERR_PLAYERISNOTENOUGH, ERR_DATABASE. `CMD_ENTRY_GAME` (`FUN_00558170`,
   slot +0x7c) sends `entry` = `TRUE`/`FALSE` and `side` = `HOME` (arg == 0) or
   `AWAY`. `CMD_LEAVE_ROOM` (0x5580f0, slot +0x74) sends no fields. The parsers
   for `WATCH_START_SESSION` and `WATCH_READY_START_SESSION` were not located.
   **OPEN.**
8. **Chat.** `CMD_SEND_TEXTCHAT` (`FUN_00559fd0`, slot +0x9c) sends
   `channel=ROOM`, `statement`, `list_flg`, `list_pid`. `CMD_WATCH_TEXTCHAT`
   parser `FUN_005587a0` (slot +0xa0) reads `from_pid` u32, `statement`, `name`.
9. **The match.** In-match traffic is the usual set (docs/pes2013-in-match.md),
   plus `CMD_SET_COMMU_MATCHINFO` when the mode is 5, 7, 8 or 9.

### 5. Summary table

| command | builder | request fields | reply fields read | server state / pushes | grade |
|---|---|---|---|---|---|
| SET_CURRENT_COMMU | 0x562af0 | commu_id (num) | result only (0x561620, slot 8) | set the player's current community; later commands are scoped by it | OBSERVED |
| RESET_CURRENT_COMMU | 0x562bb0 | none | result only (0x561680, slot 9) | clear the current community | OBSERVED |
| SET_COMMU_OPTION | 0x562ef0 | commu_id (**text = name**), commu_description, password, commu_card_open_level (MEMBER_ALL/OWNER_ONLY/CLOSED) | result only (0x561750, slot 0xc) | update the current community; owner only; `GET_COMMU_INFO` reflects it | OBSERVED (name = INFERRED) |
| JOIN_COMMU_MODE | 0x57cef0 | none | result only | none needed | OBSERVED |
| LEAVE_COMMU_MODE | 0x57d120 | none | result only | none needed | OBSERVED |
| SET_COMMU_MATCHINFO | 0x689a90 / 0x6460f0 ev12 | 6 numbers (possession/shot/suffer_shot _h/_a) | result only | store match stats (INFERRED) | OBSERVED |
| SET_COMMU_TEAM, SET_COMMU_LEAGUE_OPTION, *_COMMU_LEAGUE*, ENTRY_COMMU_LEAGUECELL, DEL_COMMU_LEAGUEMEMBER, JOIN/LEAVE_COMMU_VERSUS, APPLY/REPLY_COMMU_(VERSUS)MATCH | none | never sent | none | none; refusal is harmless | OBSERVED (absence) |
| WATCH_COMMU_MATCH(_WAITING), WATCH_COMMU_VERSUSMATCH_WAITING | none | never registered | none | do not push | OBSERVED (absence) |
| REQWATCHL_COMMU_ROOMLIST/_MATCHLIST/_PLAYABLEMATCHLIST/_PLAYABLEVERSUSMATCHLIST/_COMPEMEMBERLIST | none | never requested | none | none | OBSERVED (absence) |
| JOIN_SESSION (community match) | 0x557e00 | session_kind, session_category, commu_id | result, room_id (u32), owner_pid (u32), both required | create or match a session room; pushes WATCH_ROOMSTATE_SESSION / WATCH_START_SESSION | OBSERVED; room semantics INFERRED; answered by the World (2026-10-02) |
| JOIN_INVITEDSESSION | 0x557fe0 | pid, room_id | result, session_kind, session_category, owner_pid | add to the room; roster via REQWATCHL_ROOMPLAYERLIST_SESSION | OBSERVED |
| WATCH_ROOMSTATE_SESSION | registered 0x558400 | - | result, event (OwnerChanged/AppointOwner/Kicked/StateChanged), owner_pid, state | push on owner or state change | OBSERVED |

## Lobby, quick match, post-match

## PES 2013 lobby commands: quick match, widget match, mail, nice, nickname, reject, misc

Source: `pes13-online.bin` (running-client dump, base 0x400000). Decompiles in
(scratch decompile, not kept).
OBSERVED means read from code. INFERRED means a reading of purpose or of what
the server must do that the code does not spell out.

Codec reminders: read codec 0xce5bc0 16-byte entries {name,type,dest,size}, types
4=i32 5=u32 3=u16 8=text-fixed 9=text; a failed field fails the whole table.
Write codec 0xce58e0 20-byte entries {name,type,0,0,value}: 2=text, 0=number.
Named getters: 0xce5b10 text (returns a nested `{...}` value as its raw text, which
the caller re-parses with 0xce5180), 0xce5700 i32, 0xce5660 u32.

### 0. Commands with NO sender in this client (OBSERVED)

Scanned the whole dump for every 4-byte reference to each name string (all copies,
incl. UTF-16 and substrings "SHORTMAIL", "CHATENAB", "P2PDATA", "CMD_%"). The only
references are the kind table (0x15e0xxx, read by 0x5af9e0) and the error table
(0x1416xxx). No builder names them, so the PC client never sends them and never
registers a watch for them:

CMD_START_QUICKMATCH (non-NTL; string only in dispatcher 0x10fac10, never named),
CMD_CANCEL_STARTQUICKMATCH (non-NTL; only compared by the NTL job router as an
incoming msg), CMD_RETRY_AUTOMATCH, CMD_SEND_SHORTMAIL, CMD_DEL_SHORTMAIL,
CMD_DEL_SENDSHORTMAIL, CMD_GET_SHORTMAILLIST, CMD_GET_SHORTMAIL,
CMD_GET_SENDSHORTMAIL, CMD_WATCH_SHORTMAIL, CMD_SET_CHATENABLE,
CMD_SET_READINFORMATION, CMD_SET_TRACKRECORD, CMD_SET_XSESSION,
CMD_SEND_ROOMP2PDATA, CMD_SEND_ROOMP2PDATABYPID, CMD_REQWATCH_NETWORK_PLAYERNUM,
CMD_REQWATCH_QUICK_PLAYERNUM, CMD_SEND_IPANDPORT (non-NTL), CMD_SET_DLC_CHECK_RES.
MSG_QUICK_MATCH_MEMBER_NOTICE / _REPLY (non-NTL) live only in the non-NTL job
(ctor 0x10ecfa0, size 0xaec), which nothing starts.

Consequence: refusing these is harmless for this client; a generic
`result="NOERR"` echo is a safe default for other builds (INFERRED). The only
shortmail command it sends is CMD_GET_SENDSHORTMAILLIST (sec. 4).

### 1. Quick match (the only path the PC client uses): CMD_START_QUICKMATCH_NTL

#### 1.1 What the game does (OBSERVED)

Scene composite ctor 0x5e56a0 (vtable 0x1424110, tick 0x5e5f90) embeds: main
machine +0x18c (ctor 0x630b60), CANCEL_STARTQUICKMATCH_NTL obj +0x1048 (vtbl
0x1430868, machine 0x62bfc0), SEND_QUICK_GAMEBEGINNING_HOPE +0x11d4 (vtbl
0x14307f0, machine 0x62bc80), CANCEL_QUICK_GAMEBEGINNING_HOPE +0x1354 (vtbl
0x1430808, machine 0x62bd60), WATCH_MATCHING_CONDITION +0x14d4 (vtbl 0x1430780,
machine 0x62b890).

Main machine start 0x630a10: builds qmatchsetting={type,player_num,game_time,
has_guestplayer,is_rating,is_coach_mode,pass_level,is_pass_level,is_team_power}
(0x62ed90), sets `my_pid`, names **CMD_START_QUICKMATCH_NTL**. That name is in no
kind group, so dispatcher 0x10fa170 (arm 0x10fac97) creates a dedicated local job:
ctor **0x10e6d30**, 0xe10 bytes, vtable 0x15313f8 (slot +0x0c tick 0x10e8610,
slot +0x10 message router 0x10e8270). **CMD_START_QUICKMATCH_NTL itself never
goes on the wire**; the job talks to the server with MSG_QUICK_*_NTL messages.

Job ctor parses the game's request: svrtype (text-fixed 16, conn selector at
job+0x75/+0x85), qmatchsetting (text, re-parsed), my_pid (i32 at job+0x1f8).
`type` must be OC_RANK/OC_FREE/COMPE/ML_RANK/ML_COMPE (-> 0,1,3,4,5) else local
ERR_CLIENT_OPTFORMAT.

#### 1.2 Wire flow (all OBSERVED unless marked)

The job's router 0x10e8270 matches incoming messages by `msg` only (no rqid).

1. **C->S `MSG_QUICK_REQ_MATCHING_START_NTL`** (sender 0x10e6650, write codec):
   `msg`, `result="NOERR"`, `type` text, `player_num` num, `game_time` text,
   `is_rating` text, `has_guestplayer` text, `pass_level` num, `is_pass_level` text,
   `is_coach_mode` text, `is_team_power` text. No pid: the server identifies the
   player by connection. Send failure -> ERR_CLIENT_SENDFAIL. Arms 40 s timer
   (state 0x10e49e0 -> ERR_CLIENT_TIMEOUT).
2. **S->C `MSG_QUICK_MATCHING_START_RES_NTL`** (parser 0x10e4340):
   `result` text, `tryCount` i32, `ping` u16, `pingAdd` u16, all required (else
   ERR_CLIENT_SVRFORMAT). result==NOERR -> game gets `result=ERR_QMATCH_STARTMATCHING,
   try_info={try_count,ping,ping_add}` = "searching" (0x6307d0). Other result ->
   job ends with that code (game treats ERR_PLAYERNOTEXIST, ERR_CHECK_LANG/GUEST/
   CPU/NATTYPE/BLACKLIST specially, 0x62e3c0). Then 190 s timer (0x10e4980).
   Peer reference sent tryCount=3,ping=100,pingAdd=50 for the non-NTL variant.
3. Optional **S->C push `CMD_WATCH_MATCHING_CONDITION`** (WATCH kind, never sent by
   client; machine 0x62b890, parser 0x62b650): `result` NOERR, `rating_abs` u32,
   `manner_less` text, `manner_more` text, `team_power_abs` u32. Only updates the
   searching UI. Non-NOERR re-arms. The server's current handling (treating it as a
   poll and putting the introduction in it) does not match the client.
4. **S->C `MSG_QUICK_MATCH_MEMBER_NOTICE_NTL`** (parser 0x10e75d0): top level
   `result` text, `member_num` i32 (0..8, else SVRFORMAT), `derby_income` i32,
   `is_old_member` text, then `member=[{...},...]` read as `member[i]` text and
   re-parsed. Each record, all required, in table order:
   `matching_order` i32, `is_owner` text("YES"), `pid` i32, `pname` text,
   `nickname_id` i32, `manner` text, `ntl_nat_type` u32, `host_addr` text,
   `reflexive_addr` text, `relayed_addr` text, `has_guestplayer` text("YES"),
   `is_begin` text("YES"), `from_country` i32, `from_area` i32, `is_restricted`
   text("YES"), `rating` i32, `ml_rating` i32, `ml_team_name` text, `ml_base_team_id`
   i32, `ml_team_type` text, `team_power` u32.
   Addresses are parsed by 0x54f700: braces stripped, then `address_family` i32 and
   `sa_data` text, i.e. `host_addr={address_family=..,sa_data=".."}` exactly as the
   server already sends in roomplayer_list. Guest (`has_guestplayer=YES`) reduces the
   non-guest count (+0x20c). 0x10e3a20 then validates matching_order (distinct; one
   member has 0; INFERRED from partial read) else SVRFORMAT. Game receives
   `result=ERR_QMATCH_NOTICE,player_num,derby_income,member=[...]` (builder
   0x10e6b30/0x10e4db0) and shows the members. The recipient's own pid must be in
   the list (0x10e3e60 marks self done). NOTE: `corpus/pes2013/reference/
   quickmatch-member.txt` (0x62d3c0 table, `name`,`country`,`area`,`side`,
   `is_leader`,`ping_result`) is the job->game internal record, NOT the wire.
   OBSERVED (two retail clients, 2026-09-26): right after this push each client
   starts sending `CMD_SEND_NOTICE pid_list=[<the other pid>],data="<own pid>"`
   about twice a second, the room peer barrier of `pes2013-match-entry.md` §2,
   while neither has accepted or entered a room. No MEMBER_REPLY is sent while the
   notices go unanswered. The server therefore relays notices between players who
   hold reservations in the same quick match room, not only between occupants.
   With that and the accept routed to the World, two retail clients go from
   Matchmaking Settings through MEMBER_REPLY, MATCHING_RES, ACCEPT_MATCH_OFFER_RES
   and the owner's SET_GAMEMEMBERENV / SET_GAMEMEMBER to the HOME/AWAY team
   select of a Ranking Match (OBSERVED, 2026-09-26).
5. Client pings every other member P2P (NTL, peer table 0x1a23dd8). When all
   non-guest members are done (0x10e7490):
   **C->S `MSG_QUICK_MATCH_MEMBER_REPLY_NTL`** (0x10e5980):
   `msg="MSG_QUICK_MATCH_MEMBER_REPLY_NTL",result="NOERR",pid=0` (literal 0).
   Per failed peer (0x10e57b0): `...,result="ERR_PING_REFUSAL",pid=<peer pid>`.
   If non-guest count == requested player_num, arms 40 s timer.
6. **S->C `MSG_QUICK_MATCHING_RES_NTL`** (0x10e4a40): `result` only. NOERR -> game
   gets ERR_QMATCH_PRECONNECT; other -> job ends with it.
7. **C->S `MSG_QUICK_ACCEPT_MATCH_OFFER_NTL`** (0x10e6450): `msg`, `result="NOERR"`
   (or `ERR_PING_REFUSAL`). 40 s timer (0x10e4920).
8. **S->C `MSG_QUICK_ACCEPT_MATCH_OFFER_RES_NTL`** (0x10e5b90): `result` text;
   NOERR then `member=[{pid=i32,matching_order=i32},...]`, exactly member_num
   entries from step 4, each pid must be a NOTICE pid (else SVRFORMAT). Client
   assigns sides itself (0x10e3c30): owner (is_owner=YES) HOME; the rest by
   matching_order sequence 1,3,5,7,6,4,2,0. So every recipient must get the same
   list (INFERRED). Game gets `result=NOERR,player_num,derby_income,member=[..]`.
9. The router also accepts server echoes of `MSG_QUICK_REQ_MATCHING_START_NTL`,
   `MSG_QUICK_ACCEPT_MATCH_OFFER_NTL`, `MSG_QUICK_MATCH_MEMBER_REPLY_NTL`: result
   NOERR ignored, anything else ends the job with that code. No ack is needed.

#### 1.3 After NOERR (game, 0x630710)

Owner (a member with owner flag and pid == own pid): hosts the NTL session, sends
**CMD_SET_GAMEMEMBERENV** (envlist: list_num, list of {pid, side HOME/AWAY,
sideLeader YES}, 0x62fb90/0x630620) then CMD_SET_GAMEMEMBER, plus
WATCH_ABNORMALEND/FORFEITEDGAMEEND (0x62e600). Non-owner joins the owner's session
P2P (0x630220 -> 0x10db6a0). From there it is the in-room/in-match protocol
(docs/pes2013-in-match.md). INFERRED: the server must create a room/game context
holding the matched members with the owner as host, because the next commands are
room-scoped. On session failure the client sends CMD_CANCEL_DECIDE_QUICKMATCH, or
CMD_LEAVE_ROOM when it is not owner and member count > 2 (0x62ea20).

#### 1.4 The side commands (all SENDRECV, reply = result only, OBSERVED)

- **CMD_CANCEL_STARTQUICKMATCH_NTL** 0x62bfc0 (user cancel) / 0x62e8f0 (after
  ERR_GETPLAYERFAIL). No fields. 0x62bfc0 retries every 3 s, up to 5 times within
  35 s, while result is neither NOERR nor ERR_MATCHPHASE. The same reply is also
  seen by the job (by msg): NOERR -> job ends ERR_QMATCH_CANCELED (search closes);
  ERR_MATCHPHASE -> job continues (too late to cancel). Server: drop from queue ->
  NOERR; if already past pairing -> ERR_MATCHPHASE (INFERRED).
- **CMD_CANCEL_DECIDE_QUICKMATCH** 0x62ea20: no fields; any reply ends the scene.
  Server: dissolve the decided match / room (INFERRED).
- **CMD_SEND_QUICK_GAMEBEGINNING_HOPE** 0x62bc80 and **CMD_CANCEL_QUICK_
  GAMEBEGINNING_HOPE** 0x62bd60: no fields, reply not even checked (scene states
  4/5 in 0x5e5f90). INFERRED: toggles this member's `is_begin` in later NOTICEs
  (start with the members found so far).

### 2. Widget (team-rank) matching (OBSERVED fields)

- **CMD_START_WIDGET_MATCHING** 0x6a5a60, SENDRECV: `room_id` num. Reply result
  only; non-NOERR -> CMD_CANCEL_WIDGET_MATCHING.
- **CMD_CANCEL_WIDGET_MATCHING** 0x6a2bc0 (retry x5/35 s like above) and 0x6a43c0:
  `pid` (own), `room_id`. Result only.
- **CMD_WATCH_WIDGET_MATCHING_RES** WATCH push, armed by 0x6a5b00 with a 300 s
  limit, parsed by 0x6a5770: `result` (ERR_MATCHING_TIMEOUT ends it; other error ->
  cancel), `matching_state` SEARCHING | FOUND | CANCEL | TIMEOUT, `user_list_num`
  i32, `teamrank_user_list=[{pid u32, name text, is_owner text, side text,
  is_leader text, nickname_id u32, host_addr text, reflexive_addr text,
  relayed_addr text, ntl_nat_type u32}]` (0x6a48e0/0x6a38c0, all required).
  FOUND -> 30 s, then the owner sends CMD_SET_GAMEMEMBERENV as in 1.3. Server:
  pair two rooms and push FOUND with both rooms' users (INFERRED).

### 3. Post-match: SEND_NICE family (machine 0x6460f0, OBSERVED)

All SENDRECV, reply result only (non-NOERR -> state 3).
- **CMD_SEND_NICE** (0x647946): `pid` = target player.
- **CMD_SEND_NICE_TEAMRANK** (0x647985): `to_pid` target, `pid` own.
- **CMD_SET_TEAMRANK_EVALUATION** (0x6479d6): `pid` own, `evaluation` =
  trunc(float*100) as number.
Server: count nices for the target; `team_match_nice_num` and `evaluation_average`
are read elsewhere (0x55ae59/0x55ae6b, 0x59ae07, 0x5a598d) (INFERRED link).

### 4. Other commands

- **CMD_SET_NICKNAME** 0x64c710 (async object, vtbl 0x1430248): sends
  `nickname_id_list=[a,b,c,]` built raw with a trailing comma (0x64c7f4). Sequence
  in 0x64cc40: compute newly earned ids locally (0x64bde0), SET_NICKNAME if any, then
  **CMD_GET_UNLOCKEDNICKNAMELIST**, parsed by 0x64c950: `nickname_id_list_num` u32,
  `nickname_id_list[i]` u32 (< 170). Server: add ids to the player's unlocked set,
  return it from GET_UNLOCKEDNICKNAMELIST (INFERRED semantics).
- **CMD_SET_MATCHREJECTPID**: 0x686780 sends `pid`, `is_reject="YES"`; 0x649150
  sends `pid`, `is_reject="NO"`. Result only. **CMD_GET_MATCHREJECTLIST** parse
  (0x587160): `reject_list_num` i32, `reject_list=[{pid u32, pname text}]`. Server:
  store and return; skip rejected pairs in matching (INFERRED; ERR_CHECK_BLACKLIST).
- **CMD_SET_TEAMDATALOADED** 0x61bbc0: `pid` own. Sent from the entry/team-select
  scene (0x5d5e00 case 2, 0x5d6320) next to ENTRY_GAME/SET_GAMESIDE/LEAVE_GAME;
  reply polled by 0x61bc20 -> 0x61ba60 (result check). Result only.
- **CMD_SET_KONAMIID** 0x649c90: `konamiid` text, `konamiid_password` text; on
  error 0x649bd0 keeps `result`. Result only; server stores for CMD_GET_KONAMIID
  (`konamiid` text).
- **CMD_GET_SENDSHORTMAILLIST** 0x63a800 / 0x63a240: `smail_num` i32,
  `smlist=[{smail_id i32, to_pid u32, to_name text, date u32, mes_subject text}]`.
  No received-mail command exists in this client (sec. 0).
- **CMD_SEND_IPANDPORT_NTL** (0x5913b0, 0x6290f0): already handled; the non-NTL
  command is unused.

### 5. Table

| command | reply fields (type) | server state / pushes | grade |
|---|---|---|---|
| CMD_START_QUICKMATCH_NTL | never on wire (local job) | answer MSG_QUICK_* below | OBSERVED |
| MSG_QUICK_REQ_MATCHING_START_NTL (C->S) | reply MSG_QUICK_MATCHING_START_RES_NTL: result text, tryCount i32, ping u16, pingAdd u16 | enqueue player by connection | OBSERVED |
| CMD_WATCH_MATCHING_CONDITION (push) | result, rating_abs u32, manner_less text, manner_more text, team_power_abs u32 | optional UI push | OBSERVED |
| MSG_QUICK_MATCH_MEMBER_NOTICE_NTL (push) | result, member_num i32, derby_income i32, is_old_member text, member=[21-field record] | push to every paired member, same list | OBSERVED fields; INFERRED sameness |
| MSG_QUICK_MATCH_MEMBER_REPLY_NTL (C->S) | none needed | NOERR,pid=0 = pings ok; ERR_PING_REFUSAL,pid=X = X unreachable | OBSERVED |
| MSG_QUICK_MATCHING_RES_NTL (push) | result text | after all members replied NOERR | OBSERVED fields; INFERRED trigger |
| MSG_QUICK_ACCEPT_MATCH_OFFER_NTL (C->S) | reply MSG_QUICK_ACCEPT_MATCH_OFFER_RES_NTL: result, member=[{pid i32, matching_order i32}] | then create room with owner | OBSERVED fields; INFERRED room |
| CMD_CANCEL_STARTQUICKMATCH_NTL | result (NOERR / ERR_MATCHPHASE) | dequeue | OBSERVED |
| CMD_CANCEL_DECIDE_QUICKMATCH | result only | dissolve match | OBSERVED / INFERRED |
| CMD_SEND_/CANCEL_QUICK_GAMEBEGINNING_HOPE | none checked | is_begin toggle | OBSERVED / INFERRED |
| CMD_START_WIDGET_MATCHING | result | queue room_id | OBSERVED |
| CMD_CANCEL_WIDGET_MATCHING | result | dequeue | OBSERVED |
| CMD_WATCH_WIDGET_MATCHING_RES (push) | result, matching_state, user_list_num i32, teamrank_user_list=[10 fields] | push SEARCHING/FOUND | OBSERVED |
| CMD_SEND_NICE | result | count nice for pid | OBSERVED / INFERRED |
| CMD_SEND_NICE_TEAMRANK | result | count for to_pid | OBSERVED / INFERRED |
| CMD_SET_TEAMRANK_EVALUATION | result | store evaluation*100 | OBSERVED / INFERRED |
| CMD_SET_NICKNAME | result | add to unlocked set; GET_UNLOCKEDNICKNAMELIST returns nickname_id_list_num u32 + list u32 | OBSERVED / INFERRED |
| CMD_SET_MATCHREJECTPID | result | add/remove pid; GET_MATCHREJECTLIST: reject_list_num i32, reject_list=[{pid u32,pname text}] | OBSERVED |
| CMD_SET_TEAMDATALOADED | result | none required | OBSERVED |
| CMD_SET_KONAMIID | result | store konamiid | OBSERVED |
| CMD_GET_SENDSHORTMAILLIST | smail_num i32, smlist=[{smail_id i32,to_pid u32,to_name,date u32,mes_subject}] | empty is fine | OBSERVED |
| SEND/DEL_SHORTMAIL, DEL_SENDSHORTMAIL, GET_SHORTMAILLIST, WATCH_SHORTMAIL, SET_CHATENABLE, SET_READINFORMATION, SET_TRACKRECORD, SET_XSESSION, SEND_ROOMP2PDATA(BYPID), REQWATCH_NETWORK/QUICK_PLAYERNUM, RETRY_AUTOMATCH, SEND_IPANDPORT, SET_DLC_CHECK_RES, START_QUICKMATCH, CANCEL_STARTQUICKMATCH | never sent by this client | none | OBSERVED (absence) |

## Competition leagues and sessions

## PES 2013: competition-league, session and misc commands, read from the client

Source: `pes13-online.bin` (base 0x400000), static only. Decompiles were scratch output and are not kept
(string-annotated). OBSERVED = read from code at the named address. INFERRED = a link not read, or a
meaning attached to an observed value.

### 0. Helpers used below (OBSERVED)

| addr | role |
|---|---|
| 0x5896f0(name) | name + submit a request (0x5af9e0 looks the kind up in 0x15e12b8) |
| 0x5897a0(key,v) | `key=%d` (pid-style number) |
| 0x589740(key,str,1) | `key="str"` |
| 0x589840(str) | raw append (used for a pre-built record) |
| 0xce57b0(out,key,type,i32,u32,str) | record writer; type 0 `%d`, 1 `%u`, 2 `"str"`, 3 raw |
| 0xce58e0 | write codec, 20-byte entries {name,type,i32,u32,str} with the same type codes |
| 0x5896b0 | copy the received message text; 0xce5180 parses it |
| 0xce6140 / 0xce60a0 / 0xce6010 / 0xce5f80 | path getters: text / int32 / uint32 / uint16 |
| 0x588e50 / 0x589250 | handle getters: text (0xce5b10) / uint32 (0xce5660) |
| 0x589650 | `result != "NOERR"`; 0x589640 `== NOERR`; 0x589550(key,val) compares a field |
| 0x10f96e0(t,s) / 0x10f97b0(t,s) | enum string->index (-1 if unknown); 0x10f9780(t,i) index->string |
| 0x55b2e0(cmd,result) | error string -> dialog id |

Enum tables used: 0x02 FALSE/TRUE; 0x11 MATCH_1..MATCH_4; 0x14 SECOND_ROUND_EXIT/FINAL_ADVANCEMENT/END_PLAYOFF;
0x18 NORMAL_END/BEFORE_ERR/GAMEING_ERR/TIMEOUT/DEGRADE; 0x23 game phase; 0x26 NOTHING/PAY/FREE;
0x56 OwnerChanged/AppointOwner/Kicked/StateChanged; 0x5c COMMU_SESSION/FRIEND_SESSION;
0x5d FREE_MATCH_1VS1/TEAM_FREE_MATCH/TEAM_RANK_MATCH; 0x5e SESSION_MENU_WAITING/ROOM_MENU_WAITING/SETENV/GAME/
RESULT/DISCONWAIT/RESULTWAIT/FORFEITEDGAME; 0x64 NO/YES.

League reply dispatchers (0x5be490.. 0x5c1740) share one error convention (OBSERVED): non-NOERR ->
`+0x14f4` = 0 for `ERR_DATABASE`, else 2; the scene then shows the dialog id from 0x55b2e0 or 0x20f000c.

### 1. Never referenced by code (OBSERVED: the name string's only references are the kinds table 0x15e12b8 and the error tables 0x1416xxx)

CMD_CREATE_COMPLG (0x141e38c), CMD_QUIT_COMPLG (0x141e5f0), CMD_ADD_COMPLG_RESULTS (0x141e374),
CMD_JOIN_DIGEST (0x141e644), CMD_LEAVE_DIGEST, CMD_UPDATE_ROOMSTATE_SESSION (0x141dc18),
CMD_WATCH_INVITATION (0x141ed68), CMD_WATCH_COMPLG_GAMEDATA (0x141ef78), CMD_AUTH_NPTICKET (0x141d24c),
CMD_SET_XSESSION. The PC client never sends or registers them. CMD_WATCH_COMPLG_MATCHNOTICE has a
register function (0x5b7c90) with **no caller and no pointer** -> never registered.
UPDATE_ROOMSTATE_SESSION and WATCH_INVITATION are also absent from the session module's 19-entry
id table (0x5567c0). NPTICKET/XSESSION: INFERRED console (PS3/X360) commands.

### 2. Local jobs, never on the key-value wire (OBSERVED)

The job dispatcher 0x10fa1c0 has its own arms for CMD_REG_SVRLIST (0x10fab02), CMD_DOWNLOAD_AD
(0x10fa832) and CMD_CONNECT_SVR (0x10fad22).
- **CMD_CONNECT_SVR**: the string 0x1501db8 is only compared in the dispatcher; nothing names it.
- **CMD_REG_SVRLIST**: gate machine 0x590850 (0x5908ed/0x590f14) registers the bootstrap gate locally
  (docs/pes2013-bringup.md); completes NOERR in-process.
- **CMD_DOWNLOAD_AD**: builder 0x5bcdc0(filename): `uri="<URL list entry 0xd = ADFILE>",filename="<name>"`,
  called from the competition-entry scene 0x60f790 state 6 when the competition info record has a
  non-empty ad file name (+0x478). The job handler (ctor 0x12ad5e0, vtable 0x15313b8) downloads over
  HTTP and synthesises `result="NOERR", received_size=..,buf_addr=..` itself (0x12ad8e0; failure text
  `result="ERR_CLIENT_SENDFAIL"` at 0x12ad570). A server refusal on the KV connection is never seen.

### 3. Competition league (object at [0x16e9fd4], accessor 0x5b1240)

#### Per command

**CMD_JOIN_COMPLG_MODE** - SENDRECV. Unit vtable 0x1436344 (update 0x66d9f0, ctor 0x66d890, created by
scene ctor 0x60d1b0, vtable 0x142c310). Request (0x66da50): `jdlc_type="NOTHING"` (enum 0x26 index 0,
a literal; the 0x11350b0 call result is discarded). Reply: state 2 waits for any message, calls 0x589650
and **ignores its result** -> done. Result only, and errors are not acted on. OBSERVED.

**CMD_LEAVE_COMPLG_MODE** - SENDRECV, unit vtable 0x1439c10 (update 0x683290, ctor 0x683130, scene ctor
0x61ad90, vtable 0x142f0d8). No fields. Reply result read and ignored. OBSERVED.

**CMD_JOIN_COMPLG** - SENDRECV. Builder 0x5b5650(compe_id, is_entry), handle +0x47d4:
`compe_id=<int>,is_entry="YES"|"NO"`. Parser 0x5b5700 (dispatcher 0x5be490):
`result` (text), then **`is_select_team` (text NO/YES) is required even on error** - if missing or not
NO/YES the whole reply is dropped and the request never completes. NOERR -> `+0x4860=1`,
`+0x4861 = (is_select_team==YES)`, `+0x14f8 = +0x6c0 = compe_id`. Error -> `+0x485c =
0x55b2e0("CMD_JOIN_COMPLG", result)` shown as a dialog by the scene; `ERR_COMPE_BEFORE_ENTRYTIME`
leaves global 0x16e9fd8 set. Senders: entry scene 0x60f790 state 5 (`is_entry=YES`, after
GET_COMPLG_INFO succeeds), re-enter scene 0x611e50 state 2 (`is_entry=NO`). OBSERVED; meaning of
is_entry (register vs re-enter) INFERRED.

*What `is_select_team` decides (READ).* `is_select_team` means "the team is already selected, skip
team select". `YES` skips the team-select scene, and the server must send `NO` to get it.
- The parser looks the value up in enum 100 (0x10f96e0(100, s)), whose table in the dump is
  `0="NO"`, `1="YES"`. So `+0x4861 = 1` exactly when the value is `YES`. Every error reply clears it
  to 0.
- `+0x4861` has one reader, the accessor 0x5b1ad0 (`mov al,[ecx+0x4861]`), and that accessor has one
  caller, team-select scene 0x6769b0 state 1 (0x676a54: `mov ecx,edi`, where edi is the complg
  object; `call 0x5b1ad0; cmp al,1`). If the flag is 1, the scene sets `+0x18c=1` and goes to state 9.
  State 9 calls 0x7334f0(3, scene), which finishes the scene. **CMD_SET_COMPLG_TEAM is not sent and
  no team-select screen is shown.** This matches the two retail clients that got `YES`: they skipped
  straight to the cup menu.
- If the flag is 0, state 1 checks the global 0x16e9fd8 (accessor 0x5b1fb0; the cup menu sets it
  around 0x5d41ce-0x5d538a, and a JOIN_COMPLG error other than `ERR_COMPE_BEFORE_ENTRYTIME` clears
  it; what it means has not been read).
  - Global set, non-ML (`+0x3a294==0`): the scene picks a random team from the record at `+0x2d40`
    (accessor 0x5b1a70; 0x50 groups of five u16 slots from `+0x12c`, -1 = empty). With no record it uses
    team 0. Then it goes to state 3, which sends SET_COMPLG_TEAM with no UI.
  - Global clear, non-ML: 0x676620 opens the team-select UI (states 2/7/8 run 0x676830), then state 3
    sends SET_COMPLG_TEAM. A failure there goes to error 0x20f000c.
  - ML mode: state 3 sends the team from `[0x16ea008]+0x630`.
- State 4 waits for the SET_COMPLG_TEAM reply (`+0x497c==0`), and states 5/6 (0x5b2020/0x5b2050)
  then finish.
- Where the `+0x2d40` record comes from has not been traced. The entry scene's GET_COMPLG_INFO is the
  likely source (INFERRED).

*No other reply decides whether team select runs (READ).* CMD_GET_COMPLG_TEAM_DATA (entry scene
0x60f790 state 8) only loads the stored team:
- If its record at `+0x24f80` is valid (`+0x25614`) and the record's team id at `+0x90` is neither 0
  nor -1, the scene calls 0x5b1890 (which writes the cup team id to `+0x1498`) and 0x5b2410 with the
  members at `+0x92`.
- With an invalid record, or team id 0 or -1, nothing is loaded. That is the "team 0, all players
  blank" seen when `YES` was sent and no SET_COMPLG_TEAM had ever happened.

CMD_GET_COMPLG_MYENTRY_COMPEID is not read by either scene.

So the server should send:
- **`NO` for a player with no cup team.** The client then shows team select and sends
  SET_COMPLG_TEAM.
- **`YES` for a player who already has one,** together with a GET_COMPLG_TEAM_DATA reply carrying
  that team's id (not 0 or -1) and its members. Otherwise the match starts with team 0.

Whether the scene order runs the entry scene, then the team scene, then the lobby is INFERRED (from
the 0x7334f0(3) "next" calls and the retail observation), not read from the scene table.

**CMD_LEAVE_COMPLG** - SENDRECV. Builder 0x5b5a20, handle +0x4868, no fields. Parser 0x5b5a70 (via
0x5be530): result only; NOERR -> `+0x48f0=0`. Senders 0x677d60 and 0x683010 (state 2, compe from
0x5b1290). OBSERVED.

**CMD_SET_COMPLG_TEAM** - SENDRECV. Builder 0x5b5c50(team_id), handle +0x48f4, called from team-select
scene 0x6769b0 state 3 (ML mode: team from [0x16ea008]+0x630). Wire:
```
team_id=<%u u16>,team_name="<text>",member_num=<%d>,member=[{gameplayer_id=%u,uniform_number=%u,
 injury_data={part=%d,symptom=%d,level=%d,level_no_self_conscious=%d},injury_all=%d,injury_one=%d,
 now_yellow_card_count=0,now_red_card_count=0,goal=0,assist=0,total_yellow_card=0,total_red_card=0,
 tiredness=%d},...,]
```
Each member is `{...}` followed by `,`, so the list ends `,]` (a trailing comma the server must accept).
Parser 0x5b69a0 (via 0x5be5d0): result only; NOERR -> `+0x497c=0`. OBSERVED.

**CMD_REQWATCH_COMPLG_PLAYERNUM** - REQWATCH. Builder 0x5b6b80, handle +0x49a0, **no fields** (the
competition is implied by the server's state). Sent by 0x620990 state 3, after GET_COMPLG_INFO.
Parser 0x5b6bc0 (via 0x5be650, polled every tick from state 0x1869e and re-armed with 0x58e650/0x58e690):
`result` text, `player_num` int32 (both required); NOERR -> `+0x4a28 = player_num`. So: reply with the
request's rqid, then push updates under the same msg. OBSERVED.

**CMD_REQWATCHL_COMPLG_MATCHLIST** - REQWATCHL (`match_list_num/match_list/match_id`, max 8). Two
instances, both **no fields**: 0x5b8790 (handle +0x67f0, scene 0x67f390) and 0x5b87d0 (handle +0x7e08,
scenes 0x678db0/0x6808e0). A third prep 0x5b8740 writes `compe_id` into handle +0x51d0 but never names
it; its poll is the stub 0x5b1d70 (returns true): dead. Parsers 0x5beb40 / 0x5bf090: `match_count`
(text, enum 0x11 MATCH_1..4), `match_list_num` int32, `match_list` items with `match_id` u32,
`game_phase` (enum 0x23) and `home`/`away` records (inner fields not read here). OBSERVED.

#### Pushes (WATCH, no rqid check)

| push | register fn (handle) | parser | fields | effect |
|---|---|---|---|---|
| CMD_WATCH_COMPLG_END | 0x5b6da0 (+0x4a2c) | 0x5b6df0 via 0x5be6e0 | result, end_kind (enum 0x14, required), is_disqualified (NO/YES, optional) | YES -> +0x70d. end 0 -> +0x708=2, 1 -> 3 (+0x70e), 2 -> 5 (leave lobby scene) |
| CMD_WATCH_COMPLG_ABORT | 0x5b7200 (+0x4abc) | 0x5b7240 | **none** (any non-empty message) | +0x4b44=1, +0x708=6; lobby 0x61b0d0 -> state 7 |
| CMD_WATCH_COMPLG_MATCH_START | 0x5b7350 (+0x4b48) | 0x5b73b0 via 0x5be790 | result, is_match_start (FALSE/TRUE) | NOERR -> +0x708=4, +0x4bd0=is_match_start |
| CMD_WATCH_SERVERMATCHEND | 0x5b7610 (+0x4bd4) | 0x5b7680 via 0x5be870 | result, limit_time int32 (optional, default 0) | NOERR -> +0x4c5c=1 |
| CMD_WATCH_COMPLG_MATCH_START_TIME | 0x5b7870 (+0x4c64) | 0x5b7990 via 0x5be900 | result, is_waiting_time (FALSE/TRUE), match_start_time u32 (required when TRUE) | +0x4d74/+0x4d78. Same parser serves CMD_GET_COMPLG_MATCH_START_TIME (0x5b78f0, handle +0x4cec) |
| CMD_WATCH_COMPLG_END_MATCH | 0x5b7cd0 (+0x4e04) | 0x5b7d30 via 0x5bea00 (polled in 0x679140) | result, end_kind (enum 0x18), is_pk, is_draw (FALSE/TRUE), win_pid u32 - all required | +0x4e8c = 1 if win_pid == own pid ([0x16e9f58]+8) else 2; flags GAMEING_ERR +0x4e94, BEFORE_ERR +0x4e95, DEGRADE +0x4e96, TIMEOUT +0x4e97 |

Registration order (lobby scene 0x61b0d0, OBSERVED): state 2 WATCH_COMPLG_END; state 3 MATCH_START,
SERVERMATCHEND, MATCH_START_TIME, END_MATCH; state 4 polls them. Scene 0x673d30 registers END and
ABORT, then sends CMD_GET_COMPLG_MATCH_START_TIME.

#### League flow, as the client drives it (order OBSERVED per scene; the scene-to-scene order INFERRED)

1. Mode entry: CMD_JOIN_COMPLG_MODE `jdlc_type="NOTHING"` -> reply `result="NOERR"`.
2. Menu lists: CMD_GET_COMPLG_KIND_LIST / CMD_GET_COMPLG_LIST (not in scope; already handled elsewhere).
3. Entry (0x60f790): CMD_GET_COMPLG_INFO `compe_id` -> CMD_JOIN_COMPLG `compe_id,is_entry="YES"` ->
   reply `result="NOERR",is_select_team="YES"|"NO"` -> [CMD_DOWNLOAD_AD, local] ->
   CMD_GET_COMPLG_TEAM_DATA `pid` (0x5ba930, reply 0x5ba990) -> team scene.
4. Team (0x6769b0): CMD_SET_COMPLG_TEAM (above) -> `result="NOERR"`.
5. Lobby/wait (0x61b0d0): client registers the six watches. Server state: per competition, the set of
   entered pids and their teams; answer CMD_REQWATCH_COMPLG_PLAYERNUM with `result="NOERR",player_num=N`
   and push updates.
6. Kick-off: push `CMD_WATCH_COMPLG_MATCH_START_TIME result="NOERR",is_waiting_time="TRUE",match_start_time=<u32>`
   (countdown), then `CMD_WATCH_COMPLG_MATCH_START result="NOERR",is_match_start="TRUE"` to both players.
7. Match scene 0x679c40: CMD_GET_COMPLG_TOURNAMENT (reply parser 0x5bf5f0) then
   **CMD_GET_COMPLG_PLAYOFF_MATCH_NTL** (0x5bb100, no fields; reply 0x5c0520: `match_table_num`,
   `match_count` at the top level, `match_table=[{home={...}, away={...}}]` (see "The playoff start"
   below), records carry `team_id`, `host_addr`,
   `reflexive_addr`, `relayed_addr`, `ntl_nat_type`, `team_name`, `ml_team_type`, `xsession_info`
   (0x5bc050)). State 7 finds its own pid as home or away and takes the **other side's record as the P2P
   peer** (0x5b2c90). That reply is what pairs two players; it is the league analogue of the room's
   player list.
8. After the match: CMD_WATCH_COMPLG_END_MATCH `result,end_kind="NORMAL_END",is_pk,is_draw,win_pid`
   to both; at the end of the round/competition CMD_WATCH_COMPLG_END `end_kind`.
9. Exit: CMD_LEAVE_COMPLG, CMD_LEAVE_COMPLG_MODE.

#### Stages: qualifying, then the playoff (READ 2026-10-01 unless marked)

Two retail clients, OBSERVED: with `status="ENTRY"` the cup menu reads "Qualifying Round", "Users/Capacity
1/2", "Qualifying Round: 2:00 - 1:00" and offers "To Next Match", "Game Plan" and "Qualifying..."; the entry
dialog says qualifying is decided by points over 3 matches. "To Next Match" sends
`MSG_QUICK_REQ_MATCHING_START_NTL` with `type="COMPE"`, `game_time="GT05"`, `player_num=2`, and the pair then
run the ordinary quick-match and match-setup sequence (member reply, accept, `CMD_SET_GAMEMEMBERENV`,
`CMD_SET_GAMEMEMBER`, `CMD_GET_COMPLETEDWINTEAMLIST`, `CMD_GET_COMPLG_TEAM_DATA`, `CMD_SET_GAMETEAM`) to the
pre-match screen. With `status="STARTED"` and no `PRE_RESULTS` data the menu read "Eliminated in the
Qualifying Round" with "Qualifying Round data" and "To Top Menu".

- **status**, table 0x13 at `0x168e6ec`: `NOCREATE`, `CREATED`, `PERMITSTART`, `ENTRY`, `STARTED`,
  `ENTRY_CLOSED`, `MATCH_CLOSED`, `FINISHED`, `CANSELED`, `END`, `CLEARED`, `DELETED` (0..11). The list
  parser 0x5b31e0 and the details parser 0x5b3fc0 store it at `+0x8c` of the competition record (`+0x2dcc`
  of the complg object for details). Which code turns it into the menu's stage text was not found; none of
  the record accessors 0x5b1330/0x5b1350/0x5b20b0/0x5b2120/0x5b2150 reads it.
- **Record times** (list codec table at 0x5b3622..0x5b36ee): `+0x10` entry_start_time, `+0x14`
  entry_end_time, `+0x18` match_start_time, `+0x1c` match_end_time, `+0x20` compe_end_time. The menu data
  (0x61f6f0) copies `+0x10`, `+0x18`, `+0x20`; the widget (0x6f8f30) prints the "Qualifying Round" line
  from `+0x18` to `+0x20`. 0x5b1450 compares now with `+0x1c` and a later time makes scene 0x675580 raise
  error 0x20f0041.
- **CMD_GET_COMPLG_PRE_RESULTS**, the qualifying table. Builder 0x5b9620:
  `compe_id`, `start_rank`, `get_count`, `get_pid` (0 for none), `get_cl_pid` (own pid only in some kinds).
  Parser 0x5b9730 (poll 0x5bfd40, which completes on `NOERR` even when the parse failed): `rank_num` i32
  (at most 1000; the loop count), `start_rank` i32, `rank_count` i32 (the table's length; paging bound),
  `compe_name` (non-empty), `date` u32, then `rank_list[i]` records each with `rank`, `rank_by_team`,
  `team_id` (u16), `pid` (u32), `win_count`, `lose_count`, `draw_count`, `point`, `score`, `loss`,
  `scorediff`, `update_date` (u32), `rating`, `ml_point`, `continuous_win`, `npid` (text), `is_qualifier`
  (`NO`/`YES`, table 100; anything else fails), `name` (non-empty). Outside Master League the team name is
  taken from the client's own data by `team_id` (0x5ad490 -> 0x5ad2f0), and an empty one fails. Lines are
  0x160 bytes from `+0xca40`, so the store holds 100. Stored: date `+0xc9c0`, rank_count `+0xc9c4`,
  start_rank `+0xc9c8`, rank_num `+0xc9cc`, valid `+0xc9d4` (accessor 0x5b1e40).
- **Who asks**: the cup home scene (vtable 0x1437330; methods 0x674e30 update, 0x674f50 request, 0x674fe0
  poll) asks every 0x708 ticks for `get_count=1`, `get_pid`=own and shows that line's `rank` (with an
  ordinal, 0x6f8750) only when its `pid` is the player's (0x61f6f0, 0x61f180). The "Qualifying Round data"
  scene 0x673000/0x6731d0 pages by `start_rank`/`get_count`, asks with `get_pid`=own to find the player,
  shows dialog 0x1fa0074 when `rank_num` is 0, and pages up to `rank_count`.
- **End of qualifying**: CMD_WATCH_COMPLG_END (0x5b6df0) `end_kind` `SECOND_ROUND_EXIT` sets the stage
  `+0x708=2` and clears the advanced flag `+0x70e`; `FINAL_ADVANCEMENT` sets `+0x708=3`, `+0x70e=1`;
  `END_PLAYOFF` sets `+0x708=5`. Stages 2..5 (0x5b2180, which MATCH_START's stage 4 also satisfies) make
  the cup scenes (0x670c60, 0x670f90, 0x673990, 0x6745c0, 0x675240, 0x6764d0) leave for the next scene.
  Scene 0x671d80 then asks for the player's own PRE_RESULTS line (storing its `rank` at `+0x2fafc`) and
  `CMD_GET_COMPLG_MYRESULTS`, and goes to the advancement scene (0x671c40 -> 0x69e600) only when `+0x70e`
  (0x5b14b0) is set.
- **CMD_GET_COMPLG_MYRESULTS** (builder 0x5ba8f0, parser 0x5bfed0, poll 0x5c16b0 which fails only on
  `ERR_DATABASE`): `match_result_num` i32 (below 21), `team_id` u16, `team_name` (non-empty), `my_rank` u16,
  `match_result_list[i]` with `gameend_reason` (table 0x21) and `home`/`away` records (0x5bb1a0). A
  result-only `NOERR` is skipped by the reader (0x5b1e80 returns null).
- The client's own names for the stages: the details carry `prize_second_round_list` (8) and
  `prize_tournament_list` (5, table 0x16 `VICTORY`, `SECOND_PLACE`, `BEST_4`, `BEST_8`,
  `FINAL_ADVANCEMENT`), and three `gametime` and `usable_ball_pre/playoff/final_num` values, so the client
  knows a qualifying ("pre"/second round), playoff and final stage.

What this server does with it (`crates/pes-era-keyvalue/src/pes2013_compe.rs`,
`crates/pes-world/src/world/competitions.rs`): `status` `ENTRY` while qualifying, `STARTED` once the
playoff is drawn; a `COMPE` search pairs only entrants of the same cup who have a team and fewer than 3
qualifying matches (CHOSEN), unranked; results go on the table (3/1/0, then goal difference, goals scored,
entry order, CHOSEN); when the cup is full and at most one entrant is owed a match, each entrant gets
`FINAL_ADVANCEMENT` or `SECOND_ROUND_EXIT`, the top half (at least two, CHOSEN) is drawn best against worst,
and the playoff's first round starts. OBSERVED on two clients: both qualifiers take the playoff start
after their advancement scene and show the "Final" bracket.

#### The playoff start (READ 2026-10-01)

The cup is one parent scene with a child per step. Its child-finished dispatcher is 0x618950 (event
router 0x6193d0: event 1 = child gone, 3 = next, 4 = back), and each step's "next" handler sets the
following step from the child's result at `+0x18c`. The steps that matter here:

| step | child (factory -> ctor, update) | what it does | result -> next step |
|---|---|---|---|
| 3 | cup menu (0x6198a0 -> 0x679370, vtable 0x1437d28) | owns a task container (0x5dc5e0) whose task 0x620990 sends CMD_GET_COMPLG_INFO then CMD_REQWATCH_COMPLG_PLAYERNUM each time the menu is created, then only polls the watch. 0x69f550: `is_match_start` sets `+0x1a0=3`, stage 5 sets 4 | 0x616d10: 3 -> step 4, 4 -> step 0x25 |
| 4 | match scene (0x619910 -> 0x679880, update 0x679c40, events 0x679aa0) | state 1 registers MATCH_START, MATCH_START_TIME, SERVERMATCHEND; 2/3 CMD_GET_COMPLG_TOURNAMENT; 4/5 CMD_GET_COMPLG_PLAYOFF_MATCH_NTL, then 0x679ba0 shows the round's bracket (widget 0x679800 -> 0x6fc2a0); 6 waits for the bracket to close; 7 looks for its own pid (0x5b1250) in the table at `+0x256a8` (0x5b1ec0, valid flag `+0x256b0`) | 0x616f50: opponent found (1) -> step 7, own pid found with pid 0 opposite (0) -> step 5, not found or no table (2) -> step 3 |
| 5 | waiting scene (0x619980 -> 0x679f80, update 0x67a160, events 0x67a4c0) | first runs the advancement scene (0x671c40 -> 0x69e600, update 0x69e4f0), which sends CMD_GET_COMPLG_PLAYOFF_PLAY_OK once (builder 0x5b8170, `has_guestplayer="NO"`, a literal; re-read 2026-10-02) and goes on when any reply arrives (poll 0x5b1c90 reads nothing; the error table maps ERR_DATABASE to dialog 0x20f0046 and ERR_COMPE_NOTFOUND/ERR_COMPE_STATUS to -2); then 0x67a0e0 waits for `is_match_start` | 0x617010: 1 (match start) -> step 4, 0 -> step 6 (ML) or 10, 2 -> 0x25 |
| 7 | match connection (0x619a60 -> 0x67b660, vtable 0x1438288, update 0x67b720) | state 1 reads the same table, sets both sides' pids, teams (from the TOURNAMENT player list) and addresses, and creates the connection child (0x67c1d0 -> 0x6a0ef0, which also registers CMD_WATCH_FORFEITEDGAMEEND and CMD_WATCH_ABNORMALEND); no table or no opponent -> dialog 0x20f000c | - |

`is_match_start` is `+0x4bd0`, written only by the MATCH_START push parser (0x5b73b0 via 0x5be790, polled by
the lobby scene 0x61b0d0) and cleared only by the competition reset 0x5b2440. So once a round has started,
every cup menu goes straight to the match scene.

The PLAYOFF_MATCH_NTL parser 0x5c0520 reads, in order: `match_table_num` (at most 8), then `match_count`
from the **top level** (0x5c0694, key 0x141c42c, table 0x11, stored at `+0x256a8`, 0..3), then for each
`match_table[i]` (non-empty) the `home` and `away` records (0x5bc050: `name`, `pid` at record `+0x98`,
`team_id`, the three addresses, `ntl_nat_type`, `team_name` which must resolve to a non-empty name,
`ml_team_type` read unchecked, `xsession_info` through the stub 0x5c2e30). A `MATCH_4` table marks the
final. Any failure clears the table (0x5b0ab0 at 0x5c069d) and leaves `+0x256b0` at 0.

OBSERVED failure, explained by the above: with `match_count` inside each tie and not at the top level, the
descriptor read failed, the match scene found no table, went back to the cup menu (step 3), which went
straight back to the match scene. The gate saw TOURNAMENT, INFO, PLAYOFF_MATCH_NTL and PLAYERNUM about once
a second from each client, no dialog and no error code. The PLAY_OK requests seen 2-3 times per client
before that are the advancement scene, which more than one step creates (INFERRED from the four callers
of its factory: 0x671f27, 0x678b9e, 0x678e2d, 0x67a198).

### 4. Sessions (network-state object [0x16e98c8], ctor 0x5391f0, vtable 0x140a81c; session module ptr +0x264, created at state 0 by 0x535ae0 -> 0x558ef0)

The module (0x558b90 creates 0xbc-byte command objects by id from table 0x5567c0) holds slots:
0 GET_JOINEDCOMMULIST, 2 GET_COMMU_MEMBERLIST, 5 JOIN_SESSION (+0x6c), 6 JOIN_INVITEDSESSION (+0x70),
7 LEAVE_ROOM (+0x74), 8 START_SESSION (+0x78), 9 ENTRY_GAME (+0x7c), 0xa WATCH_START_SESSION (+0x80),
0xb WATCH_ROOMSTATE_SESSION (+0x84), 0xc REQWATCHL_ROOMPLAYERLIST_SESSION (+0x88), 0xd READY_START_SESSION
(+0x8c), 0xe WATCH_READY_START_SESSION (+0x90), 0xf SEND_NOTICE, 0x10 WATCH_NOTICE (+0x98),
0x12 WATCH_TEXTCHAT (+0xa0). Network-state states 0..0xc dispatch through 0x538c40.

| command | builder / register | request | reply / push parser | fields read |
|---|---|---|---|---|
| CMD_JOIN_SESSION | 0x557e00 from 0x538e60 | `session_kind="FREE_MATCH_1VS1"|"TEAM_RANK_MATCH"|"TEAM_FREE_MATCH",session_category="COMMU_SESSION"|"FRIEND_SESSION",commu_id=<int>` (0x587a00 is cdecl; verified the two strings are not swapped) | 0x556ee0 poll, 0x556a20 parse (0x538fa0) | result; room_id u32; owner_pid u32 |
| CMD_JOIN_INVITEDSESSION | 0x557fe0 from 0x539050 | `pid=<own>,room_id=<int>` | 0x556f40 poll, 0x556fa0 parse (0x539130) | result; session_kind (enum 0x5d); session_category (enum 0x5c); owner_pid u32 |
| CMD_START_SESSION | 0x558130 from 0x5353a0 (only if own pid == owner +0x1ac) | no fields | 0x557190 | result only |
| CMD_READY_START_SESSION | 0x5582b0 from 0x5382f0 sub-state 7 | `pid=<own>` | 0x557250 | result only |
| CMD_WATCH_START_SESSION | 0x5583a0, registered right after the JOIN send | - | 0x557310 (in 0x5380e0) | result only |
| CMD_WATCH_READY_START_SESSION | 0x5586a0, registered when START arrives | - | 0x5575b0 (in 0x5382f0) | result only |
| CMD_WATCH_ROOMSTATE_SESSION | 0x558400, with the JOIN send | - | 0x557390 | result; event (enum 0x56); owner_pid u32 if OwnerChanged; state (enum 0x5e) if StateChanged |
| CMD_REQWATCHL_ROOMPLAYERLIST_SESSION | 0x558460 / 0x558580 (`room_id`) from 0x535640 after the join reply | `room_id=<int>` | 0x55a920 | roomplayer_list_num, roomplayer_list=[{pid,name,host_addr,reflexive_addr,relayed_addr,ntl_nat_type,room_player_id,nickname_id,contribution_prize,team_match_nice_num,evaluation_average,stats,game_entry_no,is_team_data_load}] (codec-tables 0x55a920) |

Session ENTRY_GAME (slot 9, 0x558170) sends `entry="TRUE"|"FALSE",side="HOME"|"AWAY"`, unlike the
room path. Session WATCH_NOTICE (0x557630) reads `data` and sets a flag only when it equals `"YES"`.

#### Session flow (per-state code OBSERVED; server obligations INFERRED)

1. Slots come from CMD_GET_JOINEDCOMMULIST (0x558fe0 parses `commu_num,clist=[{commu_id,commu_name,commu_type}]`,
   0x536240 marks slots live); kind 3 selects FRIEND_SESSION.
2. JOIN_SESSION -> reply `result="NOERR",room_id=R,owner_pid=P`. Client registers WATCH_START_SESSION and
   WATCH_ROOMSTATE_SESSION with the send, then ROOMPLAYERLIST_SESSION `room_id=R` -> network state 4.
3. State 4 (0x5380e0): polls ROOMSTATE/ROOMPLAYERLIST; waits for `CMD_WATCH_START_SESSION result="NOERR"`.
4. Owner's overlay (0xb50bb0) sends CMD_START_SESSION -> reply NOERR; server pushes
   WATCH_START_SESSION to every member.
5. On that push: register WATCH_READY_START_SESSION (and WATCH_NOTICE when not invited, `+0x1b4==0`),
   30 s deadline, state 7 (0x5382f0): member notices (SEND_NOTICE/WATCH_NOTICE), ENTRY_GAME
   `entry,side` (sub-state 5/6), READY_START_SESSION `pid` (7/8), then wait for
   `CMD_WATCH_READY_START_SESSION result="NOERR"` (9). Sub-state 10: when the member count
   (0x539650) is >= 2 it posts a type-0xb event carrying room_id (+0x1a8); scene base 0x732bc0
   turns that into message 0x400004d (match). Any failure -> LEAVE_ROOM (0x5580f0) and error 0x3c80007.

#### Reachability on PC

- JOIN_INVITEDSESSION runs only from 0x539050, which requires the event object 0x19ecc08 to hold type
  0xa (invite) with room_id at +0x18. Only the static initialiser 0x123b7f0 writes the object by address;
  no caller of the getter 0x123b850 stores to +0x08/+0x18 (scanned every call site). INFERRED: a
  console invitation (XMB/Guide) path, dead on PC.
- JOIN_SESSION runs from overlay state 0xb51eb0. The overlay (ctor 0xb50910 via 0x7323a0) is spawned by
  the scene base 0x732bc0 on a type-0xa event, on a non-empty pending list `[0x16e98c8]+0x248` (never
  appended to: only cleared or erased at 0x5361ad/0x5371f9/0x539354; the append at 0x539500 sits in a
  block Ghidra marks unreachable), or on input 0xb (0x11341b0(0xb) on the pad object 0x113a430(0x10)).
  INFERRED: reachable on PC only through that input, in a network menu with `[0x16e98c8]+0x61` set. Not
  verified live.

#### Re-read 2026-10-02: the gap report's remaining refusals

Every NUL-delimited copy of each name was found in the image and every 4-byte reference to each copy
listed (OBSERVED). Where the only references are the command-kind table (`0x15e07c8`..`0x15e1250`) and
the (command, error) dialog table (`0x1415db0`..`0x14174fc`, searched by `0x55b2e0` with the name of a
reply that has arrived), the command is never sent:

- Never sent: `CMD_AUTH_NPTICKET`, `CMD_SEND_PSID` (PES 2021 sends it; this client has no builder),
  `CMD_SET_XNADDR`, `CMD_SET_XSESSION`, `CMD_RETRY_AUTOMATCH`, `CMD_SEND_IPANDPORT`,
  `CMD_SEND_ROOMP2PDATA(BYPID)`, `CMD_SET_CHATENABLE`, `CMD_SET_READINFORMATION`, `CMD_SET_TRACKRECORD`,
  `CMD_SET_DLC_CHECK_RES`, `CMD_REQWATCH_NETWORK_PLAYERNUM`, `CMD_REQWATCH_QUICK_PLAYERNUM`,
  `CMD_UPDATE_ROOMSTATE_SESSION`, `CMD_ADD_COMPLG_RESULTS`, `CMD_CREATE_COMPLG`, `CMD_QUIT_COMPLG`,
  `CMD_JOIN_DIGEST`, `CMD_LEAVE_DIGEST`, and the ML commands of the never-sent list below
  (`ACK_ML_MARKET_PRICE`, `DECIDE_ML_MYTEAM_PLAYER`, `DELETE_ML_MYTEAM`, `SET_ML_MYTEAM_TYPE`, bare
  `SET_ML_NEWS_COMMENT`, `REQWATCH_ML_MARKET_PRICE`). `CMD_CANCEL_STARTQUICKMATCH` is also compared by
  the quick-match jobs (`0x10e844f`, `0x10ee64c`) as the name of a message that arrived; nothing builds it.
- Sent, and answered once the report sends what the client sends:
  - `CMD_JOIN_ROOM`, built near `0x6241a3`: `room_id` (number, scene `+0x3ac`), `is_invited` (`NO`/`YES`,
    enum 0x64 of `+0x39c`), `password` (text, `+0x3b0`). Routed to the World as a room join.
  - `CMD_BUY_ML_MARKET_GAMEPLAYER`, market machine `0x6933d0` (`gameplayer_id`), reader `0x693950`.
    Refused only for a player with no club, which no client reaches the market without.
  - `CMD_SET_LANGUAGE`, three builders: `0x54a900` (a login-flow scene by its neighbouring strings, INFERRED; vtable `0x140b868`; current
    `svrtype`; reply `0x54a830` treats anything but NOERR as an error, `ERR_DATABASE` as dialog
    `0x20f000c`, others `0x20f0025`) and the two near `0x62762e` and `0x633714`, which tag
    `svrtype="ACCOUNT"`. Observed live with `svrtype="ACCOUNT"`, answered NOERR by the account context.
- `CMD_JOIN_INVITEDSESSION`: unreachable on PC (INFERRED, above).
- `CMD_JOIN_SESSION`: reachable on PC (INFERRED, not seen live). Read further: the scene base
  `0x732bc0` spawns the overlay on input `0xb` when `[0x16e98c8]+0x60` and `+0x61` are set and the
  event record is not an invitation; `+0x61` is set by `0x535870(1)`, which about twenty network scenes
  call. The overlay (`0xb51eb0`) waits up to 20 s (`0xb50ee0`), then `0x538e60` sends `JOIN_SESSION` for
  the selected slot (`[+0x70]`, live flag `+0x84+0x48*i`, from `CMD_GET_JOINEDCOMMULIST`). A refusal ends
  in `0x538fa0` returning -1 and the overlay's error path (`0xb50a80`, code `0x1fb00d2`). Now answered
  by the session room service (next subsection).

#### Session rooms, read 2026-10-02

Read from `pes13-online.bin` for the session room service (`crate::pes2013_session`,
`pes_world::world::session_rooms`). OBSERVED unless marked.

Requests (builders): `CMD_JOIN_SESSION` `0x557e00`; the kind/category order is the push order of the
three cdecl `0x587a00`/`0x587d40` calls (`session_kind` gets the string chosen by arg2, `session_category`
the one chosen by arg1, `commu_id` arg3). `CMD_REQWATCHL_ROOMPLAYERLIST_SESSION` `0x558460` (`room_id`,
sent by `0x535640` right after the join reply). `CMD_START_SESSION` `0x558130` (no fields). `CMD_ENTRY_GAME`
`0x558170`: `entry` is `FALSE` from its only caller (`0x538891` pushes 0), `side` `HOME`/`AWAY`.
`CMD_READY_START_SESSION` `0x5582b0` (`pid`). `CMD_LEAVE_ROOM` `0x5580f0` (no fields).

Replies and pushes (readers): join `0x556a20` (`room_id`, `owner_pid`, u32 via `0x589250`, both
required); member list `0x55a920`, a table codec with 15 required fields (name, type code, destination
in the 0x9c-byte member record built by `0x55b6b0`): `pid` u32 (+4), `name` text (+8), `room_player_id`
u32 (+0x74), `host_addr`/`reflexive_addr`/`relayed_addr` text, each re-parsed by `0x54f700`,
`ntl_nat_type` u32 (+0x70), `room_player_id` again, `nickname_id` u32, `contribution_prize` text,
`team_match_nice_num` u32, `evaluation_average` u32, `stats` text, `game_entry_no` int32,
`is_team_data_load` text (== `YES`), `side` text (== `HOME` gives 0, else 1, at +0x8c); the list
replaces the client's copy each time (`0x537bc0`) and fails if longer than `0x55b630`'s capacity:
2 for `FREE_MATCH_1VS1`, 4 for `TEAM_RANK_MATCH`, 8 for `TEAM_FREE_MATCH`. Room state `0x557390`:
`event` table 0x56, `owner_pid` for `OwnerChanged`, `state` (table 0x5e) for `StateChanged`; consumed by
`0x536940`: OwnerChanged sets the owner (`+0x1ac`), AppointOwner makes the reader the owner and pauses
100 ms in state 5 (`0x538230`), StateChanged is stored at `+0x1c8` and nothing found reads it, Kicked
is ignored. `CMD_WATCH_START_SESSION` `0x557310` and `CMD_WATCH_READY_START_SESSION` `0x5575b0`: `result`
alone. The acknowledgements `0x557190` (start), `0x557250` (ready), `0x5571f0` (entry), `0x557130`
(leave), `0x5572b0` (notice): `result` alone. Session `CMD_WATCH_NOTICE` `0x557630`: `data` == `YES`.

The flow:

1. The overlay (`0xb51eb0`): state 1 waits for `0xb50ee0` (20 s, or sooner when `0x1225b90` reports
   the network objects ready), then `0x538e60` sends the join and registers both session watches
   (`0x5583a0`, `0x558400`); state 2 polls `0x538fa0`, which on success stores `room_id`/`owner_pid` at
   `[0x16e98c8]+0x1a8/+0x1ac`, sends the member list request and enters network state 4 (`0x5380e0`);
   state 3 opens the session screen (`0xb5ffb0`).
2. The owner's start (`0xb50bb0`): fewer than two members (`0x535a00`) shows `0x3c80007`; otherwise
   `0x5353a0` sends `CMD_START_SESSION`, only when the own pid is the owner, and `0x5353e0` polls it.
3. State 4 waits for `CMD_WATCH_START_SESSION`. On it: registers `CMD_WATCH_READY_START_SESSION`
   (`0x5586a0`) and, when the category value `+0x1b4` is 0, `CMD_WATCH_NOTICE` (`0x558700`); a 30 s
   deadline (`+0x1dc`); state 7 (`0x5382f0`).
4. State 7's sub-states: 1, for `+0x1b4` 0, asks `CMD_GET_JOINEDCOMMULIST` again (`0x557ad0`) and in 2
   reads `commu_num` (`0x556cb0`) and looks the community up in `clist` (`0x559340`), then sends
   `CMD_SEND_NOTICE` to the other member with YES or NO (`0x559d30`); 3 waits for its reply; 4 waits
   for the other member's notice, and a `data` that is not `YES` sets `+0x1b4` to 1. 5: the member's
   side is `HOME` when `+0x1b4` is 2, otherwise the parity of its index in the list after the client
   sorts it (`0x536120` numbers the records after a sort by `0x535820`: the owner first, then
   `room_player_id` ascending); if the list's `side` already agrees it skips to 7, else it sends
   `CMD_ENTRY_GAME` and waits (6). 7 sends `CMD_READY_START_SESSION`; 8 waits for its reply; 9 waits for
   `CMD_WATCH_READY_START_SESSION`. 10: with two members or more it posts event type `0xb` carrying
   `room_id` (record `+0x18`) and leaves the session state machine; with fewer it fails. Any failure or
   the deadline: state `0x50` sends `CMD_LEAVE_ROOM` and shows `0x3c80007`.
5. The match. The scene base (`0x732bc0`) turns event `0xb` into message `0x400004d`; the network scene
   (`0x50d750`, `0x50da90`) re-enters its menu with destination 9, and `0x511b30` builds the lobby scene
   for event `0xb` (`0x53c5b0(0x12)`: `0x9511`, `0x11`, `0x117`). INFERRED from there: mode 1 is set
   (`0x5428e0` writes `0x16e9998`), the event's `room_id` is copied to `[0x16e99e0]+0x173f0` (`0x5dfd00`),
   and the lobby scene's dispatcher (`0x5de880`) looks that id up in its room list (`0x5de670` ->
   `0x5820e0`) and joins it (`0x5de580`, `0x6249a0` hands the id to the join), which is the
   `CMD_JOIN_ROOM` built near `0x6241a3`. **Contradicted live** (two retail clients, 2026-10-02):
   neither client sent `CMD_JOIN_ROOM`, a room list request or any lobby request. After
   `CMD_WATCH_READY_START_SESSION` both showed "Community Match" and sent
   `CMD_SEND_IPANDPORT_NTL`, `CMD_SET_MYPES` and `CMD_CHECK_CHEAT`. **Corrected 2026-10-02** (read
   end to end, `docs/pes2013-match-entry.md` section 5): scene `0x117` is not a lobby scene but the
   session scene (factory `0x5c5aa0`, ctor `0x5d76e0`, class `0x1420d40`, update `0x5d7850`); the
   lobby room's entry scene and gate are not on this path, and an earlier version of this item that
   took the Start Match entry for the room path's (`0x61ee00`) was wrong: it is the session game
   object's (`0x61bc50`). The session flow from here:
   - Start Match sends `CMD_ENTRY_GAME entry=TRUE side=<own>` (`0x61bc50`); the reply is read for
     `result` only (`0x61ba60`).
   - The screen (state 5) leaves for the match only when the session state `[0x16e98c8]+0x1c8`
     (written by `0x536940` from `CMD_WATCH_ROOMSTATE_SESSION event=StateChanged`, its only writer
     `0x536a91`) is `SETENV` (`0x535000`, then `0x5d6130` starts the launcher `0x142f298`). The
     server pushes it to every member once all have entered.
   - After the match the launcher ends (`0x5d6280`), the session game object sends
     `CMD_LEAVE_GAME pid=<own>` (`0x61c340`, reply `result` only, `0x61c3a0`), and the scene goes
     back through state 2 (`CMD_GET_COMMU_MEMBERSRESULTS_VS`, HTTP) to state 5. The state is still
     `SETENV` unless the server changed it, which relaunches the match alone (observed live: one
     client at "Establishing communications", the other told communications with other users were
     lost, after one sent `CMD_SET_FORFEITEDGAMEEND`). The server answers each `CMD_LEAVE_GAME` from
     a session member with `StateChanged` `ROOM_MENU_WAITING` to that member (CHOSEN value; the
     client treats an unset state and `ROOM_MENU_WAITING` alike, `0x61ca30`).

#### The session kinds, and the multi-player free match (read 2026-10-02)

OBSERVED unless marked. `+0x1b4` in the flow above is the session's kind, not its category: it has a
setter `0x534f60` and a getter `0x534f40`, `0x538e60` passes it to `CMD_JOIN_SESSION` as the argument
that chooses `session_kind` (0 or 1 `FREE_MATCH_1VS1`, 2 `TEAM_RANK_MATCH`, 3 `TEAM_FREE_MATCH`;
`0x557eb7`), the session scene copies it to `+0x188` (`0x5d67b8`) and the match launcher switches on it
(`0x61b4b0`: `[0x16e98c4]` = `0xb` + kind). The member's notice turning it from 0 to 1 (state 7,
sub-state 4) is a community match becoming a friendly one.

The overlay's three entries set it (`0xb5300f`, from the selection `[0x18c6c6c]`, which wraps over
0..2): entry 0 is kind 0 (1 from a friends' slot, `0x534de0` == 3), entry 1 kind 2, entry 2 kind 3.
The language archive (`dt05_e.img`, first ESYS blob) has the labels in that order, "Join a 1 VS 1
Session", "Join an Inter Community Match Session", "Join a Multi-player Free Match", and the session
names in kind order 0..3: "Community Match Session", "Friendly Match Session", "Inter Community Match
Session", "Multi-player Free Match Session" (INFERRED: the labels' order is the entries'). The help
text: a Multi-player Free Match is played "with multiple users represented on both the HOME and AWAY
sides", users "freely decide how many users will be on either team", and "one user will assume
control of a single player"; an Inter Community Match forms one team to take on another community's.
So free two against two and three against three are `TEAM_FREE_MATCH` sessions, and the inter
community match is the team-rank matching (`CMD_START_WIDGET_MATCHING` when `[0x16e98c4]` is `0xd`).

A multi-player free match:

- Holds up to eight members (`0x55b630`); starting needs two (`0xb50bb0`, `0x539650`).
- Default sides: the parity of the member's place in the client's sorted copy (`0x53885b`; kind 2
  puts everyone at home).
- On the session screen a member moves to the other side: the scene's kind-3 panel (`+0x1d8`) posts
  message `0x5000060` and, when the panel's `+0x160` is 2 (`0x6c2930`), the scene sends
  `CMD_SET_GAMESIDE room_id=<session room> side=<the side its own record does not show>` (`0x5d6820`
  -> `0x61bd20`, `side` through enum `0x22`), reads `result` only (`0x61be40` -> `0x61ba60`) and
  redraws from its own record (`+0x208`, side at `+0x8c`) in the member list. The other kinds' panels
  have no side change. Start Match is the same `CMD_ENTRY_GAME` (`0x61bc50`) with the record's side.
- The host's `CMD_SET_GAMEMEMBERENV` (`0x5c51b0`) lists the Multiplayer slots 1..8 (`0x10d9a90`),
  skipping a slot whose `+0xd8` is set: per slot `sideLeader` `YES` when `+0x124` bit 31 is set,
  `side` `AWAY` when bit 30 is, `pid` from `+0x60`; then `list_num`. INFERRED: `+0xd8` marks a local
  guest, so two consoles with a guest each send two entries.

What this server does (CHOSEN where marked): `CMD_SET_GAMESIDE` from a session member is the member's
side choice, kept by the World and pushed to every member as the member list; the catalog's `NOERR`
answers it, as for a lobby room. The match is set up once every member has entered, however many.
The host's sides name one leader per side; the World records the match with the session's other
members as well, each on the side the member list shows (CHOSEN: Konami's rule for counting a
multi-player match is not known), so every member's history has it with its side's result. The match
is unranked, so `CMD_WATCH_GAMEADDPOINT` carries `player_count=0` to every member.

Where a multi-player free match shows, read 2026-10-04 (READ unless marked; messages are
`dt05_e.img` section << 16 | record):

- The community record's reader (`0x59e910`) stores `member_num`, `login_member_num`,
  `commu_division`, `commu_total_rank`, `complete_num`, `one_free_match_num`, `team_free_match_num`,
  `team_rank_match_num`, `win_average` in that order (destinations `+0x100` .. `+0x120` of its
  output, `0x59ee63` .. `0x59f016`). `0x575f40` copies them into a community list row (stride
  `0x1e0`): `+0x148` members, `+0x14c` logged in, `+0x150` rank, `+0x154` one free, `+0x158` team
  free, `+0x15c` team rank, `+0x160` win average (`0x575f94` .. `0x575fde`).
- The list's value column (`0x6b0cd0`, switch on the row widget's `+0x180` at `0x6b101d`, table
  `0x6b113c`) shows one of them under its label: 0 members, "Membership size" (`0x2bc02d7`); 1
  `one_free_match_num`, "Community Match" (`0x2bc0283`); 2 `team_rank_match_num`, "Inter Community
  Match" (`0x2bc0290`); 3 `team_free_match_num`, "Multi-player Free Match" (`0x3c8000b`); 4
  `win_average` divided by 100.0 and printed `%3.1f` (`0x2bc02f8`), "Inter Community Match Win Rate"
  (`0x2bc02d4`). Nothing else in the image reads `+0x118`/`+0x158`, so the community's count of
  multi-player free matches is the whole of what `team_free_match_num` shows.
- INFERRED from the help text: a Community Match is "a 1 vs 1 online match against another member
  of your Community ... you will be able to check the match records between individual members"
  (`0x790086`); the offline community's records say "[Individual Match Records] only keep records of
  1 VS 1 Matches between Users" (`0x79006b`). So the versus results (`COMMU_STATS`,
  `CMD_GET_COMMU_MEMBERSRESULTS(LIST)_VS`) are 1 VS 1 records.

What this server does: the World's result now carries the session it was played in
(`Message::MatchResult::session`: kind, community, stored match id, every member's side). A match
in a session of any kind but 1 VS 1 books no head-to-head (`crate::pes2013_commu_stats::book`), so
neither side leader nor any other member gets a versus entry and the COM never does. A stored
multi-player free match in a community session (not a friends' session, not ended abnormally) is
kept by every member who receives the result, by match id (CHOSEN, `teamfree:<id>` in the versus
record), and `team_free_match_num` is the number of distinct matches kept for the community.
`win_average`, read again 2026-10-04: besides the list cell, the community's own screen divides it by
100.0 and prints `%3.1f` (`0x6a95be`, read as unsigned), and those are the only two places the
community record's value is shown. So it is the Inter Community Match win rate in hundredths of a
percent (5000 shows 50.0). The top-100 board's rows (`CMD_GET_COMMU_TEAMRANK_TOP100`, reader
`0x5a0aa0`: `commu_id` +0, `commu_name`, `win_average` +0x54, all u32 but the name) are shown by the
ranking board, whose value cell (`0x6b4100`) prints every decimal it shows divided by 100.0
(`%3.1f`, `%0.2f` or `%2.2f` by board) and anything else as `%d`; which board a ranking is on was not
settled, so the same scale is INFERRED there from the field. The member match ranking's
`win_average` (`CMD_GET_COMMU_MATCH_RANK`, reader `0x5a22f0`, +0x6c) goes through the same cell and
stays wins per hundred (CHOSEN, unsettled). Other readers of a `win_average` key (`0x59deb0`,
`0x5a3b20`, `0x64144b`) belong to stats records this server does not send.

What this server does: the record's `win_average` and `team_rank_match_num` and the top-100 board's
`win_average` come from a community's Inter Community Matches, in hundredths of a percent
(`crate::pes2013_commu_standings::Standing::win_average`). SEAM: those matches are not kept per
community (a team-rank pairing moves the away team into the home team's room, so its community is
not on the result), so all three are 0 and the board falls back to 1 VS 1 wins for its order.
a local client-run script prints the raw values the list cell and the board cell format.

The overlay's opening job, read 2026-10-02 after a live run (R3 opened the overlay, the client sent
only `CMD_GET_JOINEDCOMMULIST`, then showed "Unable to send or receive Data."). The overlay
(`0xb53120`, states 0..0xb) checks the session link first (`0x5358e0`, `[0x16e98d4]+0x118`, set from
the connect task's `+0x11d2` through message `0x500001d`, `0x55c900` -> `0x53cbb0`); the panel opening
shows it was up. State 3 (`0xb52c40` -> `0xb52b60`) starts the job `0xb519e0`: state 0 sends the
session `CMD_GET_JOINEDCOMMULIST` (`0x5351a0`); state 1 parses it into the four slots (`0x536240`,
`0x558fe0`: `DEFAULT_COMMU` to slot 0, the others to 1 and 2, slot 3 is friends); state 2 (`0xb50d20`)
fetches `CMD_GET_WIDGET_PLAYEDUSERLIST` (`0x5351d0` -> `0x557b40`, `pid`) while `[0x16e98c8]+0x198` is
set, which every reset sets (`0x55b670`). That command is HTTP, urltype `WIDGET`, and this server
listed no URL of that kind, so it failed inside the client and the job showed `0x1fb00d2` (`0x556ba0`,
`0xb50a80`) with nothing on the wire. Its reader `0x559640` reads `result`, `play_num` (u32) and
`play_list[i]` (u32). Served now (`crate::pes2013_commu_stats`, kind `WIDGET`). After it, state 3
waits up to 15 s and sends `CMD_GET_COMMU_MEMBERLIST` for the selected slot (`0x535220` -> `0x557c70`).

The member list's watch, read 2026-10-02 after a live run in which the owner's Participants panel
stayed empty. `CMD_REQWATCHL_ROOMPLAYERLIST_SESSION` names `list_name="roomplayer_list"`,
`listnum_name="roomplayer_list_num"`, `listid_name="pid"`, `list_max=8` (observed), and its reply
passes through the generic list-watch handler (`0x12fd870`) before `0x55a920` sees it. That handler
requires `result` `NOERR` and a `list_type` (else it posts `ServerResultErr`, `0x14fc2dc`, and nothing
reaches the reader), keeps entries by the list id, removes the named ones on `DEL` and adds or
replaces otherwise, and rebuilds the whole kept list for the reader. The server now sends every
member list `ADD`, and on a departure first a `DEL` naming the departed `pid`.

How a player opens it, read 2026-10-02 (OBSERVED unless marked):

- **The button is logical 11, which is R3 (right stick click).** `0x11341b0(0xb)` on the pad
  `0x113a430(0x10)` reads bit 11 of the logical "pressed" bitset at `[pad+0x1c]+0x1c` (`0x44eb10`),
  which `0xd21670` fills from the pad's mapper (`0x1134210` binds a device and its key table). Pad
  tables are 4-byte records `(kind, code, ?, logical)`; `kind` 0 is a button, 2/3 an axis half,
  8..0xb the POV directions, 0xff unassigned. The pad defaults (`0x16a8c28`, identity) are replaced by
  a per-name preset when a device is first stored in a slot (`0x123ca50` -> `0x406a60`, presets at
  `0x16a8f20`, matched as substrings of the DirectInput product name at instance+300). The `Xbox 360` /
  `XBOX` preset (`0x16a8ea4`) gives logical 0..11 = DI buttons 3,1,0,2, Z+, Z-, 4,5,7,6,8,**9**: with the
  Xbox DirectInput order (A0 B1 X2 Y3 LB4 RB5 BACK6 START7 LS8 RS9) that is Y B A X LT RT LB RB START
  BACK L3 **R3**, the PlayStation order (triangle, circle, cross, square, L2, R2, L1, R1, START, SELECT,
  L3, R3) every Konami title uses. With settings flag `[0x19e7a76]` bit 3 set every pad uses
  `0x16a8ce8` instead, which maps through the XInput bit table `0x16ce5cc` (index 7 = `RIGHT_THUMB`,
  0x0080): R3 again. On a pad matching no preset the table stays identity (logical n = DirectInput
  button n), so on a 10-button XInput layout R3 (button 9) is logical 9, the help list (the menus
  show Back with "?" for it), Back and L3 do nothing visible and A is not confirm. Observed 2026-10-02:
  a second client whose pad was 0x045e/0x0291 did exactly that. A pad is named after its SDL
  controller mapping, and a DirectInput enumeration read
  "X360 Wireless Controller" for 0x0291 (libSDL2's built-in mapping, no preset matches) and
  "Controller (XBOX 360 For Windows)" for 0x028e. The defaults are built by `0x406930` when
  `Documents\KONAMI\Pro Evolution Soccer 2013\settings.dat` is absent (`0x123d110`, CSIDL 5): flags
  `0xc3` (XInput bit clear), slots 1..4 empty, so the name decides the table on every launch.
  a local client-run script passes an `SDL_GAMECONTROLLERCONFIG` mapping named "Xbox 360 Controller" for
  the pad it keeps, which the same enumeration read back as that name.
- **The keyboard has no default key for it.** The keyboard table (`0x18d3528`, copied from
  `settings.dat` offset 0x134, default `0x16a8c88`) maps logical 0..9 to DIK W D X A Z C Q E V B, 12..15
  to numpad 8 6 2 4, the stick to the arrows, and logical 10 and 11 to `0xff` (unassigned); the dump
  holds the same. A keyboard user has to assign "R3" in the PC settings tool first, or write
  `00 <DIK> 00 0b` at `settings.dat` 0x134 + 11*4 (file magic `WECF`, size 0x354, read by `0x123d110`).
- **Only the main pad counts.** `0x113a430(0x10)` is the pad whose id (`+0xc`) is 0x10. Id 0x10 goes
  to the pad that pressed START/a face button at a press-start prompt (`0x113a550`, called at
  `0x50fe90`), and the network scene forces pad slot 0 to 0x10 on events 3 and 10 (`0x50db1b`). Setting
  0x10 also attaches the keyboard to that pad (`0x1133ff0` -> `0x1133ef0`). A pad's slot is the
  `settings.dat` slot holding its DirectInput instance GUID (`0x123cb90`), so a second pad created after
  the first is slot 1 and never the main pad. Mask table `0x15e04f0` is unrelated: `0x57d810` uses it to
  build a menu list from a feature mask, and 0x800 is no XInput button.
- **The gate, per frame in every scene's base update `0x732bc0`:** `[0x16e98c8]+0x60` set (set at network
  init `0x539400` and restored after the few scenes that clear it); `[0x19e8688]+0x160 == 0` (another
  modal UI is not up); `+0x61` set and `+0x64`, `+0x63` clear (`0x534b40`); no overlay open (scene
  `+0x10c`); no pending posted event other than type 10. Pending invitations (`0x535a60`, vector
  `+0x248`) open the overlay without a button press. `+0x61`/`+0x64` are global, set by `0x535870(b)`
  (`+0x61` only) and `0x535d70(mode)`: mode 0 enables (`+0x61=1`, `+0x64=0`), 1 disables (`+0x64=1`), 2
  disables (`+0x61=0`), 3/4 enable only while `[0x16e98c8]+0x58` is 8, 9, 10 or 12, 5 enables while a
  session is up. `0x539400` starts with it enabled, so it stays available until a scene disables it.
- **Who sets it (by function, screen names INFERRED from the docs above):** enable with mode 0 or
  `0x535870(1)`: the online top menu (`0x5110f0` enter; `0x5107d0` restores it when a child closes; its
  item 8 disables it on entry and re-enables on return, its item 0xb/0xc opens dialog `0x1407c74` with
  mode 1), the room scene (`0x5dd530`), the lobby scene region (`0x5dec3f`, `0x5dec5a`, `0x5df6fa`),
  the match container's exit (`0x5f6e20`, so it comes back after a match), the competition lobby region
  (`0x61ae90`), the cup scenes (`0x677110`; `0x6771d0` clears it), the session screen (`0xb5e349`), and
  `0x5f37b0`, `0x6567e0`, `0x658fa0`, `0x7f47ac`, `0xbd12d7`, `0xbe4b00`, `0xc9e340`, `0xca0500`,
  `0xca1330`, `0xca3e90`, `0xd75390`, `0xd77571` (not named). 32 sites disable it with mode 2 and the
  in-match code uses mode 3/4. `0x512470` and `0x110c490` save, clear and restore it around a child.
- **What the overlay does before the join** (vtable `0x149e330`, update `0xb53120`): state 0 rechecks
  the gate; 1 waits for message `0x5000007`, then opens pending invitations, or, when no session link is
  up (`0x5358e0`: `[0x16e98d4]+0x118`), runs the connect sequence `0x53c5b0(1)`; 2 closes unless that
  link is now up; 3..5 open the session screen (`0xb51780` -> `0xb62bc0`, type chosen by `+0x58`); 6 runs
  it. `CMD_JOIN_SESSION` has one sender, `0x538e60`, run only by `0xb51eb0`, which the overlay's
  message handler (`0xb53260` -> `0xb52fd0`) installs when the session screen posts message 3 with
  action `[0x18c6c68] == 3`. The screen sets that at `0xb61165` when a confirm dialog returns 3, with the
  dialog's choice (`+0x13dc`) in `[0x18c6c6c]`: 0 -> category 0 (1 when the current slot is friends), 1
  -> 2, 2 -> 3 (`0x534f60` writes `+0x1b4`). The join then needs `[0x16e98c8]+0x264` and the current
  session slot enabled: slots 0..2 are the player's communities, filled from the
  `CMD_GET_JOINEDCOMMULIST` reply by `0x536240` (the overlay asks for it), slot 3 is friends; all four
  start disabled (`0x55b840`). A player in no community gets `0x1fb00d2` and no request.

So, on PC: be logged in to the online lobby service with the gate open (the online top menu after
login, a lobby, or a room), have joined at least one community, and press **R3** on the pad that is the
main controller (pad slot 0, the first pad the game saw); on the keyboard, bind R3 first. Then pick the
match entry on the session screen and confirm it. The button and gate are OBSERVED; the on-screen
names of the session screen's entries are not read (their text ids resolve in data files).

What the server does (`pes_world::world::session_rooms`, CHOSEN where the client does not say): a
join is matched into the oldest waiting session room of the same community and kind with a seat left
and nobody refusing the joiner, else opens one in the joiner's lobby, or the first lobby of the title
when the joiner is in none. The room is a lobby room with no occupants whose members hold reserved
seats while they wait; it is listed only to them and admits nobody by `CMD_JOIN_ROOM`. When everyone
is ready the members become its occupants, in its lobby, with the session's owner as the room's
owner, and the session is over: entry, match and result follow the room path. The member list's sides follow the client's own rule until `CMD_ENTRY_GAME` picks one. The owner
leaving hands the room to the next member (`OwnerChanged` pushed). `StateChanged`, `AppointOwner` and
`Kicked` are never pushed. Session chat (`CMD_SEND_TEXTCHAT` with `channel=ROOM` from a member in no
room) is a SEAM: refused as before.

### Inter Community Match sessions (read 2026-10-04)

READ unless marked. A `TEAM_RANK_MATCH` session (the overlay's "Join an Inter Community Match
Session", kind 2) runs the session flow above to `SETENV` like any other: up to four members, all at
home (`0x53885b`). The launcher then sets `[0x16e98c4]` to `0xd` and its child (`0x683500`, class
`0x1439c38`) holds the widget-matching machine at `+0x188` (ctor `0x6a5c90`, state function at machine
`+0xd50`):

- `0x683c20` sets the machine's mode (`+0x8e0`, parent `+0xa68`) to `[0x16e98c4] - 0xb`, so 2 for
  this kind, and `0x683950` fills it from the session: `0x537700` copies the session's `room_id`
  (`[0x16e98c8]+0x1a8`) and `owner_pid` (`+0x1ac`) and its member records (stride `0x9c`); the count
  goes to `+0x908`, the `room_id` to `+0x90c` (and to the forfeit machine's `+0x1068`), and each
  member to the list through `0x6a36f0` with two flags, the member is the session's owner and the
  member is this player.
- The machine's first state (`0x6a5bc0`) goes, for mode 2, to `0x6a5b00`: it registers
  `CMD_WATCH_WIDGET_MATCHING_RES` with a 300 s limit and, only when this player's entry carries the
  owner flag (`+0x988`), goes on to `0x6a5a60`, which sends `CMD_START_WIDGET_MATCHING
  room_id=<+0x90c>`. Every other member waits on the watch (`0x6a5770`).
- `CMD_WATCH_WIDGET_MATCHING_RES` (`0x6a48e0`) replaces that list with `teamrank_user_list`, so after
  `FOUND` the list is both teams, and the one marked `is_owner` hosts as in section 2.
- After the match the child (`0x683cd0`, state 100) builds the vote list from the machine's list
  (`0x683660`) for `CMD_SEND_NICE_TEAMRANK` and `CMD_SET_TEAMRANK_EVALUATION`; nothing else is sent to
  the server there. Back on the session screen the member sends `CMD_LEAVE_GAME` as in a 1 VS 1
  session, and the next Start Match runs the machine again with the session's own `room_id`.

What the server does (`pes_world::world::teamrank`, `pes_world::world::session_rooms`; CHOSEN where
the client does not say): two started `TEAM_RANK_MATCH` sessions searching in one lobby are paired
when their communities differ (a session's team never meets a lobby room's). The home team (the one
that searched first) keeps its room; the away team's members are seated in it and keep their seats in
their own session, whose room is held for them. The match then runs in the home room through the room
path, its result goes to all of them, and it carries both sessions' keys (`SessionMatch::opponent`),
so each member books its own side's community and result (`pes2013_commu_stats`, prefix
`teamrank:`). A community's Inter Community Matches are the distinct matches its members booked:
the record's `team_rank_match_num` and `win_average` (hundredths of a percent) and the top-100 board
read them. On `CMD_LEAVE_GAME` an away member goes back to its own session's room, and the pairing
ends when the last one has.

Run 2026-10-07 with one console a side and `[pes2013] phantom_session_members` (test only, a
phantom member listed in each session): Start Session, the pairing (`FOUND` lists the two consoles
only), kickoff and the records are OBSERVED; the host then ends each match early with
`CMD_SET_INJURYGAMEEND side=HOME`, from the match engine's event 12 (`0xc761b8`, traced with
`ev+0x30` 3 and `ev+0x34` 0). The session screen's Season row is `CMD_GET_COMMU_TOTALRESULT`'s
`team_match_stats` (READ, `0x61c1f0` keeps the standing's `+0x88`), now the community's Inter
Community tally. `STATUS.md` has the run.

### The "To Main Menu" vote after a session match (read 2026-10-04)

READ. The match container's end-of-match menu (message handler around `0xc50c20`; the decompile
names it by its messages `0x116`..`0x11b`) records a player's choice as a bit in that player's own
Multiplayer member record: the record is `[+0xa87]+0x4600 + slot * 0x398` (slot `+0x48f8`), the bits
go into its `+0x128` (`0x8000` and `0x20000` in message `0x119`, cleared with `0xffffbfff` and
`0xfffeffff` in `0x118`), and `0x10dc6e0` sends the new flags to every peer: a 16-byte packet of type
`0x13` (`htons`), the slot, the flags and an argument (`htonl`), handed to the peer layer `0x10daa00`
with destination `0xfe`. Each console counts its peers' bits for the "n/m" it shows. No `CMD_` command
is built anywhere on this path and nothing waits on a server reply, so the vote does not involve the
server. Message `0x11a` shows "Please wait for all other users to select [To Main Menu]."
(`0x200006a`, through the table at `0x16d7008`) only when the match's kind (`+0x2b08`, set by
`0xc4ed80` from `[0x16e98c4]`: `0xb` gives 5, `0xc` 4, `0xd` 6, `0xe` and `0xf` 7) is 6, an Inter
Community Match; for the others it waits 3 s and goes on. A vote stuck at "0/2" is the peer
connection, not this server.

### 5. Table

| command | reply fields (type) | server state / pushes | reachable on PC? | grade |
|---|---|---|---|---|
| CREATE_COMPLG, QUIT_COMPLG, ADD_COMPLG_RESULTS, JOIN_DIGEST | never sent | none | no | OBSERVED |
| JOIN_COMPLG_MODE | result (ignored) | none | yes | OBSERVED |
| LEAVE_COMPLG_MODE | result (ignored) | none | yes | OBSERVED |
| JOIN_COMPLG | result; is_select_team NO/YES (**required on every reply**) | entry per pid/compe | yes | OBSERVED |
| LEAVE_COMPLG | result | drop entry | yes | OBSERVED |
| SET_COMPLG_TEAM | result | store team + members | yes | OBSERVED |
| REQWATCH_COMPLG_PLAYERNUM | result; player_num int32; then pushes of the same | player count per compe | yes | OBSERVED |
| REQWATCHL_COMPLG_MATCHLIST | match_count enum 0x11; match_list_num int32; match_list[{match_id u32, game_phase, home, away}] | match table | yes | OBSERVED (home/away inner INFERRED) |
| WATCH_COMPLG_END | result; end_kind enum 0x14; is_disqualified opt | push at round end | yes | OBSERVED |
| WATCH_COMPLG_ABORT | nothing read | push aborts lobby | yes | OBSERVED |
| WATCH_COMPLG_MATCH_START | result; is_match_start TRUE/FALSE | push at kick-off | yes | OBSERVED |
| WATCH_COMPLG_MATCH_START_TIME | result; is_waiting_time; match_start_time u32 | push countdown | yes | OBSERVED |
| WATCH_SERVERMATCHEND | result; limit_time int32 opt | push | yes | OBSERVED |
| WATCH_COMPLG_END_MATCH | result; end_kind enum 0x18; is_pk; is_draw; win_pid u32 | push after match | yes | OBSERVED |
| WATCH_COMPLG_MATCHNOTICE, WATCH_COMPLG_GAMEDATA | never registered | none | no | OBSERVED |
| JOIN_SESSION | result; room_id u32; owner_pid u32 | create/join session room; push ROOMSTATE/PLAYERLIST | probably (input 0xb overlay) | OBSERVED fields / INFERRED reachability; served (`crate::pes2013_session`) |
| JOIN_INVITEDSESSION | result; session_kind; session_category; owner_pid | join invited room | no (console invite event) | OBSERVED fields / INFERRED reachability |
| START_SESSION | result | push WATCH_START_SESSION to all | if JOIN_SESSION is | OBSERVED |
| READY_START_SESSION | result | when all ready push WATCH_READY_START_SESSION | if JOIN_SESSION is | OBSERVED / INFERRED |
| UPDATE_ROOMSTATE_SESSION, WATCH_INVITATION | never sent/registered | none | no | OBSERVED |
| AUTH_NPTICKET, SET_XSESSION | never sent | none | no (console) | OBSERVED |
| DOWNLOAD_AD | local HTTP job, synthesised reply | serve ADFILE URL over HTTP | yes, not over KV | OBSERVED |
| REG_SVRLIST | local job | none | local only | OBSERVED |
| CONNECT_SVR | never named | none | no | OBSERVED |

## Master League Online

## PES 2013 Master League Online (ML) - commands, replies, and the minimum server model

Source: dump `pes13-online.bin` (base 0x400000) of the running retail client. Decompiles:
(scratch decompile, not kept) (indexed by `ml/fn.sh <addr>`), `ml/g1.c`..`ml/g9.c` (Ghidra runs this
session). Helpers: `ml/xr.py` (string/pointer xrefs), `ml/calls.py` (rel32 call index),
`ml/screens.py` (ML submenu -> commands).

Labels: **OBSERVED** = read from the client's code. **INFERRED** = semantics or a detail the code
implies but does not state. Types are the accessor used: `0xce5310` i64, `0xce53c0` u8,
`0xce5500` u16, `0xce55b0` i16, `0xce5660` u32, `0xce5700` i32, `0xce5b10` text,
`0xce6010` u32 (path getter). A field whose getter fails is either defaulted or ends the entry;
noted per field as *req* (entry skipped/loop ends) or *opt (default)*.

Every request carries `svrtype` (text, `FUN_00589720`->`0x588410`, key 0x140fb90) and almost
every one `pid` (number, `FUN_00589730`->`0x5884b0`, key 0x140fb98). OBSERVED.
All key-value ML commands are `CMD_COMMON_SENDRECV` (table 0x15e12b8): reply must echo `rqid`
and `msg`. `CMD_GET_ML_RANKING(_BYID)`, `_DIVISIONRANKING(_BYID)`, `_MARKET_*RANKING`,
`_MARKET_GAMEPLAYERHISTORY`, `_PLAYERPARAMSIZE`, `_RIVAL_RANK*` are `CMD_COMMON_HTTP` with urltypes
`ML_*` (command-kinds.txt): the kind is looked up by name when the request is named
(`FUN_005af9e0`), so even though the market machine 0x692fc0 and 0x698030 name them like any other
command, they are fetched over HTTP, and the client fails them itself unless `CMD_GET_URLLIST`
names the urltype (dialog-errors.txt, lines 225+). OBSERVED.
`CMD_GET_ML_DIVISIONRANKING(_BYID)` are the exception: no code references either name (the only
references are the kinds table 0x15e11c0/0x15e1218), so they are never fetched; their URL kinds are
served anyway (see "Divisions and skill levels" below).

### 0. Commands this client never sends (OBSERVED: no code reference to any copy of the name)

Only the handle-kind table (0x15e0e98..) and the (command, error) dialog table (0x1417244..)
reference these strings:

    CMD_ACK_ML_MARKET_PRICE        CMD_DECIDE_ML_MYTEAM_PLAYER     CMD_DELETE_ML_MYTEAM
    CMD_SET_ML_MYTEAM_TYPE         CMD_SET_ML_NEWS_COMMENT (bare)  CMD_REQWATCH_ML_MARKET_PRICE
    CMD_ADD_ML_EVENT_COMPE_TEST    CMD_GET_ML_MARKET_ENV           CMD_GET_ML_TEAM_TYPE_REVISION
    CMD_GET_ML_MYTEAM_EVENTLIST    CMD_GET_ML_MYTEAM_HISTORY       CMD_GET_ML_GAMERESULTS
    CMD_GET_ML_DIVISION(UPDATE)    CMD_GET_ML_TRADEHISTORY         CMD_GET_ML_COMPE_GAMEPLAYERLIST
    CMD_GET_ML_MYTEAM_GAMEPLAYERLIST_OLD  CMD_GET_ML_REGULAREVENTLIST  CMD_SEARCH_ML(_ALL/_LEAGUE/_NATIONAL)

(0x916077 and 0x4bd51d looked like references and are instruction bytes.) Any answer is fine;
nothing can depend on them. Keep refusing.

### 1. The ML data object and scene (the spine)

* **ML data singleton** `[0x16ea008]`, 0xe10 bytes, created by `FUN_005d01a0` (ctor 0x5cf890),
  update `FUN_005d0750` (vtable slot at 0x14202f0). It owns one request slot per command and a
  fatal-error latch `+0xe00`. OBSERVED.

  | slot | builder | command | consumer (in 0x5d0750) |
  |---|---|---|---|
  | +0xdc8 | 0x5c9a80 | CMD_JOIN_ML_MODE | result only: NOERR -> `+0x59c=1` (joined), else `+0xe00=1` |
  | +0xdcc | 0x5c9b60 | CMD_LEAVE_ML_MODE | result only: non-NOERR -> `+0xe00=1` |
  | +0xdd0 | 0x5c9c50 | CMD_GET_ML_MYTEAM | `FUN_005ca950(req,"myteam")` |
  | +0xdd4 | 0x5c9d30 | CMD_GET_ML_MYTEAM_GAMEPLAYERLIST | `FUN_005cd940` |
  | +0xdd8 | 0x5c9e10 | CMD_GET_ML_MYTEAM_PLAYER_RATING | `FUN_005ce680` |
  | +0xddc | 0x5c9ef0 | CMD_GET_ML_MARKET_CHECKLIST | `FUN_005ceaf0` |
  | +0xde0 | 0x5c9430 -> 0x5d2740 | CMD_GET_GAMEPLAN `mode=ML/ML_COMPE/COMPE` | `FUN_005cd1a0` |
  | +0xde4 | 0x5c94f0 -> 0x5d27c0 | CMD_SET_GAMEPLAN | non-NOERR and not ERR_DATANOTFOUND -> `+0xe00=1` |
  | +0xde8 | 0x5c9fd0 | CMD_GET_ML_NEWS_LIST `lang`, `news_type=COMMENT` | `FUN_005ced70(..,100,0)` |
  | +0xdec | 0x5ca120 | CMD_GET_ML_NEWS_LIST `lang`, `news_type=REGULAR` | `FUN_005ced70(..,20,1)` |
  | +0xdf0 | 0x5ca270 | CMD_GET_COMPLG_LIST (compe_mode=ML) | 0x5d0220 |
  | +0xdf4 | 0x5ca3a0 | CMD_GET_QUICKMATCHNUMBERS | 0x5c9690: `ml_match_num` i32, `ml_coach_num` i32 (opt) |
  | +0xdf8 | 0x5ca490 | CMD_GET_PLAYERNUMBERS | 0x5c9800: `ml_compe_player_num` i32, `ml_all_num` i32 (opt) |

  `+0xe00` set -> dialog 0x1fb00d2 ("unexpected problem ... server", dialog-errors.txt) ->
  `FUN_007334f0(4,data)` -> ML scene handler 0x605050 sets state 0x1c = leave ML. OBSERVED.
  Once `+0xe02` is set (end of the entry load) the update re-polls NEWS COMMENT every 60 s
  (`0xea60`) and REGULAR every 600 s (`0x927c0`). OBSERVED.

* **ML scene** vtable 0x142ab80 (ctor 0x604740): init 0x604f40, update 0x6052c0, event 0x605050,
  submenu factory 0x604ae0 (switch on `+0x139`). OBSERVED.

### 2. Entering the mode (OBSERVED order)

1. `0x604f40` (scene init) creates the data object, then sends **CMD_JOIN_ML_MODE** (only `svrtype`,
   `pid`). `+0x1ac=1`.
2. `0x6052c0`: while `+0x1ac`: if data `+0xe00` -> dialog **0x20f0012** (`FUN_00604720`) and leave;
   else when `FUN_00603cb0` (`+0xdc8==0 && +0xe00==0`) -> open submenu for state 0 (`0x650240`).
3. **Load screen** (vtable 0x14338d8, update `0x6502b0`), one command at a time, each waiting for
   its slot to clear with no `+0xe00`:
   `GET_ML_MYTEAM` -> if no team (`data+0x644==0`, i.e. `team_status != "CREATED"`) return 2 now;
   else `GET_ML_MYTEAM_GAMEPLAYERLIST` -> `GET_ML_MYTEAM_PLAYER_RATING` -> `GET_ML_MARKET_CHECKLIST`
   -> for every checklist id in client list 0xa (`FUN_0117e020(10,id)`) send
   `CMD_DELETE_ML_MARKET_CHECKLIST gameplayer_id=` (waits for any reply) -> `GET_GAMEPLAN mode=ML`
   -> sets data `+0xe02=1`, return 2.
4. Handler `0x605050` case 0 -> `FUN_00604a80(3)`:
   * `FUN_00650170` false -> state 3 (screen 0x652800). It compares `dlc_version` from
     CMD_GET_SVRVERSION (stored at `[0x16e98dc]+0x3bb0` by 0x556680 from 0x550da0) as
     `major*100+minor` against the installed DLC (`FUN_0118c0a0`). The server echoes the client's
     own `dlc_version`, so this passes. OBSERVED code, semantics INFERRED ("DLC required").
   * `FUN_006049d0` true -> state 4 (0x652a00): any squad or checklist id in client list 0xb, or
     `FUN_01178120(base_team_id)==1`. Client-local lists; the server must not hand out such ids.
   * no team -> state **1** (team creation, vtable 0x1433a70); team -> state **5** (club home,
     vtable 0x1433c20).
5. Leaving: when `+0x139==0x1c` and `data+0x59c==1`, `0x6052c0` sends **CMD_LEAVE_ML_MODE** and
   waits for `+0xdcc` to clear.

### 3. Creating a team (screen 0x650c60, requester object from 0x68bbd0, poller 0x68c220)

States (OBSERVED): 1..6 UI (base team from `data+0x630`, base team pick 0x6513f0, name entry
0x6512d0); 7 license check; 0xb send **CMD_CREATE_ML_MYTEAM** (`FUN_0068bc40`):

    team_name        text
    team_name_short  text
    base_team_id     number (param & 0xffff, key 0x143a4c8)
    check_team_name  "NO" if FUN_0118e3f0() (base team licensed) else "YES"

Reply `FUN_0068b790`: **result only**. NOERR -> `+0x1d8=0` -> success. `ERR_NGWORD` -> code 1 ->
dialog 0x1f50013, re-enter. `ERR_LICENCE` -> code 0 -> dialog 0x20f005b. Anything else -> code 3
-> dialog 0x1fb00d2 and leave ML. OBSERVED. (The client's error table also names
ERR_ALREADYEXISTS, ERR_DATABASE, ERR_NOTFOUND: all fatal here.)

After success (OBSERVED): 0x11 "created" notice -> 0x12 comment screen 0x6515c0 (sends
`CMD_SET_ML_NEWS_COMMENT_TEAM_CREATE`, INFERRED from its callers) -> 0x13 **GET_ML_MYTEAM** ->
0x14 **GET_ML_MYTEAM_GAMEPLAYERLIST** -> 0x15 **GET_ML_MYTEAM_PLAYER_RATING** -> 0x17 builds a
default game plan from the base team (`FUN_01189ba0`, into `data+0x6e8`) and sends
**CMD_SET_GAMEPLAN** (`gameplan_data_size=1256`, `gameplan_data`=2512 hex chars, `mode=ML`,
`pid`) -> waits `+0xde4` -> **CMD_GET_GAMEPLAN** -> done.

So after CREATE the server must already hold the team and a squad: the very next GET_ML_MYTEAM
must say `team_status="CREATED"` and the next GAMEPLAYERLIST must list players.

### 4. Per-command detail

#### CMD_JOIN_ML_MODE / CMD_LEAVE_ML_MODE - builders 0x5c9a80 / 0x5c9b60
Request: `svrtype`, `pid`. Reply: result only (above). State: session flag "in ML". OBSERVED.

#### CMD_GET_ML_MYTEAM - builders 0x5c9c50 (data), 0x692b40 (market refresh); consumer 0x5ca950
Result: non-NOERR other than **ERR_NOTFOUND** -> fatal. ERR_NOTFOUND (and a NOERR without the
record) = "no team". Fields, all under the record `myteam={...}` (path "myteam." + name):

| field | type | stored | missing |
|---|---|---|---|
| team_funds | u32 | +0x5a0 | 0 |
| team_name | text | +0x5a4 | "" |
| team_name_short | text | +0x5c0 | "" |
| ml_skill_level | text | +0x614 | "" | (table 0x61 spelling, `BEGINNER`..`SUPERSTAR`; see "Divisions and skill levels")
| base_team_id | u16 | +0x630 | 0xffff |
| enable_buy_num | u32 | +0x634 | 0 |
| point | u32 | +0x63c | 0 |
| team_power | u32 | +0x640 | 0 |
| total_price_old | u32 | +0x648 | 0 |
| team_resource | u32 | +0x64c | 0 |
| team_status | text | +0x644 = (value=="CREATED") | not created |

#### CMD_GET_ML_MYTEAM_GAMEPLAYERLIST - builders 0x5c9d30 (own), 0x657880 (squad screen), 0x68dbe0 (`pid`=other team)
* Data consumer 0x5cd940 (error -> fatal). `player_list_num` i32, then `player_list[i].`:
  `gameplayer_id` u32 *req*; `uniform_number` u8 *req*; `tiredness` u8 opt(0);
  `ml_condition` text opt (EXCELENT 400, GOOD 320, NORMAL 240 default, POOR 160, TERRIBLE 80);
  `injury.part`, `injury.symptom`, `injury.level`, `injury.level_no_self_conscious`,
  `injury.mcount_left` u32 all *req* (a missing one drops the player); `contract_term` u32 opt
  (900); `contract_price_list[0..2]` u32 opt(0) (3 entries); `now_yellow_card_count` u8,
  `now_red_card_count` u8, `owner_num` u32, `games` u32 opt(0). Top level `active_user_num` u32
  opt. Entry stride 0x30. OBSERVED.
* Squad-screen consumer 0x6578c0 (vtable 0x14348d8: send 0x657880, parse 0x6578c0; OBSERVED
  pairing) reads per `player_list[i].`: gameplayer_id, market_price, market_price_old, buy_price,
  market_price_max, market_price_min, uniform_number (u32 here), overall (u8), goal, assist, games
  (u32), is_trade_stop (text, `trade_stop_date`/`trade_stop_term` u32 only if it equals the
  literal at 0x14346d8), injury.{part,symptom,level,level_no_self_conscious,mcount_left},
  ml_condition, now_yellow_card_count, now_red_card_count, contract_term, owner_num. Nested ifs:
  a missing field ends that player. Send all of them.
* 0x68de00 (other team): `player_list_num`, `player_list[i].gameplayer_id`.

#### CMD_GET_ML_MYTEAM_PLAYER_RATING - 0x5c9e10; consumer 0x5ce680
`rating_num` i32, `rating_list[i].gameplayer_id` u32, `.rating` u32 (both opt 0). Squad players
missing from the list get rating 0. Error -> fatal. OBSERVED.

#### CMD_GET_ML_MARKET_CHECKLIST - 0x5c9ef0 (data), 0x659520 (checklist screen)
Data consumer 0x5ceaf0: `gameplayer_list_num` i32, `gameplayer_list[i].gameplayer_id` u32.
Screen parse 0x6594f0 = 0x5ceaf0 + 0x691820 (vtable 0x1434b78, OBSERVED): per entry also
market_price, market_price_old, market_price_max, market_price_min (u32), overall u8,
is_trade_stop text (+trade_stop_date/term u32), contract_price u32, owner_num u32, ml_condition
text; top-level `total_gameplayer_num` u32. Error -> fatal.

#### CMD_GET_GAMEPLAN / CMD_SET_GAMEPLAN - 0x5d2740 / 0x5d27c0
GET request `mode` = ML | ML_COMPE | COMPE. Reply 0x5cd1a0 -> 0x5d2530: ERR_DATANOTFOUND
accepted; NOERR with no `gameplan_data_size` accepted; if present it must be exactly 1256 (u32)
and `gameplan_data` (text) must decode (0x10ffab0) to exactly 1256 bytes, else fatal. SET request
`gameplan_data_size=1256`, `gameplan_data` = 2512-char encoding (0x10ff9d0), `mode`. SET reply:
result only; ERR_DATANOTFOUND tolerated. Store per (pid, mode), return on GET. OBSERVED.

#### CMD_GET_ML_NEWS_LIST - 0x5c9fd0 / 0x5ca120; consumer 0x5ced70
Request `lang`, `news_type` COMMENT|REGULAR. Reply: `news_list_num` u32 (capped 100/20),
`news_list[i].` `id` u32 req, `news_type` text req, `news_kind` text req, `text`, `comment`,
`name` text opt, `pid` u32 opt(-1). Errors not fatal. Empty NOERR is correct. OBSERVED.

#### CMD_SET_ML_NEWS_COMMENT_{TEAM_CREATE,TEAM_RESET,BUY,SELL,COMPE_CHAMP,RIVAL_RANK_CHAMP} - 0x68c560
Request `comment` text; BUY/SELL add `gameplayer_id`, COMPE_CHAMP `compe_id`. Reply checked in
0x68c730: `ERR_NGWORD` -> NG-word dialog, anything else -> done. Non-fatal even when refused;
NOERR is right. State: a news item (kind by command) that GET_ML_NEWS_LIST COMMENT returns.

#### CMD_GET_ML_MYRANKING - 0x68bdc0 (club home, state 4); consumer 0x68b920
u32 top-level: teampower_rank, teampower_total_rank_num, teamfunds_rank,
teamfunds_total_rank_num, rating_rank, rating_total_rank_num, `date`; all opt. Error -> fatal
(`+0x1d9=3`). Empty NOERR works.

#### CMD_GET_ML_MATCHRECORD - 0x68d710 (own), 0x68beb0, 0x68d800 (`pid`=other); consumer 0x68d900
`match_record.win_num/lose_num/draw_num` u32, top-level `consecutive_win`,
`consecutive_win_record`, `avr_get_goal`, `avr_loss_goal` u32 (averages x100). All opt. Error ->
fatal (`+0x1c4`). Empty NOERR works.

#### CMD_SET_ML_MYTEAM_BASE / _NAME / _UNIFORMNUMBER - 0x68e4a0 / 0x68e5a0 / 0x68e7f0 (slots +0x188/+0x190/+0x18c)
BASE: `base_team_id` number. NAME: `team_name`, `team_name_short`, `check_team_name` YES/NO.
UNIFORMNUMBER: `no_list_num`, `no_list=[{gameplayer_id=,uniform_number=},...]` (appended raw by
0x589840; brace layout INFERRED). All replies -> 0x68e210, result only: ERR_NGWORD code 1,
ERR_LICENCE code 0, ERR_FORBIDDEN code 2 (non-fatal dialogs), other -> code 3 fatal. OBSERVED.
State: update myteam base_team_id / names / player uniform numbers. The club home (0x652050
state 2 -> 0xc -> 0x68e780) offers renaming when the base team is licensed (INFERRED purpose).

#### CMD_RESET_ML_MYTEAM - 0x6a7330 (screen 0x697550); reply 0x6a7240
Result only; ERR_FORBIDDEN -> non-fatal, other errors fatal. On NOERR the client re-fetches
GET_ML_MYTEAM and then **sets its cached team_funds to 500000** (`data+0x5a0=500000`), then
GAMEPLAYERLIST, rebuilds and SETs the game plan, comment screen (TEAM_RESET). OBSERVED. So a
reset team (and, INFERRED, a new one) starts with 500000 funds.

#### Market (scene with requester +0x1a8; dispatch 0x695420 by the request's name)
Machine 0x692fc0 (`gameplayer_id` number each): case 4 CMD_GET_ML_TRADE_PLAYER, 5
CMD_ADD_ML_MARKET_CHECKLIST, 6 CMD_DELETE_ML_MARKET_CHECKLIST, 7
CMD_GET_ML_MARKET_GAMEPLAYERHISTORY (no pid). Machine 0x6933d0: BUY / SELL (`gameplayer_id`),
EXTEND (`gameplayer_id`, `extend_contract_term` text). ADD_ML_MARKET_CHECKLIST also from 0x65a1e0.

| command | consumer | reply fields | errors |
|---|---|---|---|
| GET_ML_TRADE_PLAYER | 0x693f70 | `trade_player.` market_price, contract_price_list[0..2], base_price, contract_price_base, owner_num, active_team_num, games, rating_avg (u32) | ERR_COMPE_ENTRY dialog |
| BUY_ML_MARKET_GAMEPLAYER | 0x693950 | market_price, contract_price, enable_buy_num, team_funds (u32; last two update the cache) | ERR_TRADE_STOP, ERR_INSUFFICIENT_FUNDS, ERR_COMPE_ENTRY dialogs; other -> refresh GET_ML_MYTEAM |
| SELL_ML_MARKET_GAMEPLAYER | 0x693c50 | market_price, enable_buy_num, team_funds; then removes player locally and SET_GAMEPLAN | ERR_TRADE_STOP, ERR_COMPE_ENTRY; other -> refresh |
| EXTEND_ML_MARKET_GAMEPLAYER | 0x695210 | contract_price, team_funds | ERR_INSUFFICIENT_FUNDS dialog; other -> refresh |
| GET_ML_MARKET_GAMEPLAYERHISTORY (HTTP kind, urltype ML_GAMEPLAYERHISTORY) | 0x694930 | owner_num i32, history_num i32, price_history=[u32,...] (closing `]` INFERRED), market_price/_max/_min **i64** | |
| ADD/DELETE_ML_MARKET_CHECKLIST | 0x695420 | result only; NOERR -> notice, error -> refresh | |

After a trade the scene refreshes GET_ML_MYTEAM, GAMEPLAYERLIST, MARKET_CHECKLIST, PLAYER_RATING
(0x6925f0, 0x692950..0x692a10). HTTP price rankings (urltype ML_PRICERANKING/POPULARRANKING/
GAINRANKING) are parsed by 0x65e140: rank_list_num, rank_list[i].gameplayer_id, market_price,
owner_num, market_price_this_week, market_price_last_week. Players to buy are otherwise picked
from the client's own database and priced with GET_ML_TRADE_PLAYER (INFERRED).

#### In-match: CMD_SEND_ML_GAMEPLAYERS / CMD_SET_ML_MYTEAM_PLAYER_RATING - 0x6460f0 states 0xd/0xe
Sent only when `[0x16ea008]` exists. SEND: `pid`, `gameplayer_id_list_num`,
`gameplayer_id_list=[id,...]`. RATING: `pid`, `rating_num`,
`rating_list=[{gameplayer_id=..,rating=round(f*100.0)},...]` (scale is the double 100.0 at
0x1544648). Reply: result only; **non-NOERR sends CMD_SEND_ABNORMALEND and ends the match**
(docs/pes2013-in-match.md, state 2). OBSERVED. State: games/playing record per player; rating per
player -> GET_ML_MYTEAM_PLAYER_RATING.

#### Secondary GETs (fields OBSERVED, all opt; empty NOERR is safe for each)
* GET_ML_MATCHEXPENSE (0x69fb60 -> 0x69f7b0): `expense` u32.
* GET_ML_MATCHINCOME_INFO (0x69fc50 -> 0x69f8c0): income, prize_income, yellowcard_count,
  redcard_count, purchase_count, team_funds, fb_bonus, derby_income (u32).
* GET_ML_EVENTLIST (0x699f50 `pid`,`lang` -> 0x69a260): event_num, event_list[i].event_date u32,
  .event_type text (TEAM_CREATE, TEAM_NAME, TEAM_RESET, ..., COMPE, RIVAL_RANK_CHAMP), .title,
  .item_list[j].item_name/.item_text.
* GET_ML_RANKING (HTTP; 0x698030 start_index, order=ASC, rankall_kind -> 0x698590): rank_list_num,
  total_rank_num, rank_list[i].{..., base_team_id, team_resource, team_power, ml_rating (u32),
  match_rec.win_num/draw_num/lose_num u16, con_win u16, team_name text}.
* Rival rank (HTTP ML_RIVAL_RANK; 0x664190/0x664440/0x6646d0/0x664d20): status fields
  is_first_login, is_rank_entry, has_rank_last, status (BEGINNER/ENTRY/INACTIVE/LESS_RIVAL/
  PENALTY); bonus income/post_team_funds. Its failure on the ML scene path is a non-fatal dialog
  0x20f000c (0x6052c0).

### 5. Playing a match (what the scene checks; OBSERVED code, meaning INFERRED)
Match entries are submenu states 0xb/0xc (screen 0x6566c0, update 0x656d10) and 0xd (0x5d2920).
Before opening 0xb/0xc/0xd the scene (0x604c90) requires the cached squad to have **>= 16
players** and, for 0xb/0xc, **>= 7 eligible** players (`FUN_005cd220`: red==0, yellow<3,
contract_term > 89, not injured; threshold `[0x151c1cc]=7`), else a notice. 0x656d10 sets the
global mode `[0x16e98c4]=7` and `[0x16e9fb8]=2|3` and hands over to the ordinary online match
scene `FUN_005e5de0`, so ML matches ride the existing room/match path; its game plan comes from
`data+0x6e8` and players from `FUN_005cba60` (squad ids) looked up in the client DB.

### 6. Minimum server model

Per pid: `ml_joined` flag; `team` = {name, name_short, base_team_id u16, funds u32 (start
500000), point, team_power, team_resource, total_price_old, enable_buy_num, ml_skill_level,
created}; `squad` = [player {gameplayer_id (must exist in the client DB and be in no client
exclusion list), uniform_number 1..99 unique, tiredness, condition, injury{part,symptom,level,
level_no_self_conscious,mcount_left}=0, contract_term (>89), contract_price_list[3],
cards, owner_num, games, market prices, rating}], >= 16 players; `checklist` = [gameplayer_id];
`gameplan[mode]` = 1256-byte blob; `news` list. Market: per gameplayer_id price, owners.

Exact replies to get past each screen:
1. JOIN: `result=NOERR`.
2. GET_ML_MYTEAM, no team: `result=ERR_NOTFOUND` (or NOERR, no record) -> creation.
3. CREATE: `result=NOERR`; server creates team + squad (who the starting players are is not in
   the client: INFERRED choose base team roster ids).
4. GET_ML_MYTEAM: `myteam={team_funds=500000,team_name="..",team_name_short="..",
   ml_skill_level="..",base_team_id=N,enable_buy_num=K,point=0,team_power=P,total_price_old=0,
   team_resource=R,team_status="CREATED"}`.
5. GAMEPLAYERLIST: `player_list_num=N,player_list=[{gameplayer_id=..,uniform_number=..,
   tiredness=0,ml_condition="NORMAL",injury={part=0,symptom=0,level=0,
   level_no_self_conscious=0,mcount_left=0},contract_term=..,contract_price_list=[a,b,c],
   now_yellow_card_count=0,now_red_card_count=0,owner_num=..,games=0, plus the 0x6578c0 fields:
   market_price,market_price_old,buy_price,market_price_max,market_price_min,overall,goal,assist,
   is_trade_stop="NO"}...],active_user_num=..`.
6. PLAYER_RATING: `rating_num=0` (or the list). CHECKLIST: `gameplayer_list_num=0`.
7. SET_GAMEPLAN: NOERR (store). GET_GAMEPLAN: stored blob or `ERR_DATANOTFOUND`.
8. MYRANKING, MATCHRECORD, NEWS_LIST: empty NOERR is enough.
9. Match: SEND_ML_GAMEPLAYERS and SET_ML_MYTEAM_PLAYER_RATING must be NOERR.
10. LEAVE: NOERR.

### 7. Table

| command | reply fields (type) | server state | grade |
|---|---|---|---|
| JOIN_ML_MODE | result | in-ML flag | OBSERVED |
| LEAVE_ML_MODE | result | clear flag | OBSERVED |
| CREATE_ML_MYTEAM | result (NGWORD/LICENCE non-fatal) | team+squad created | OBSERVED (squad content INFERRED) |
| GET_ML_MYTEAM | myteam.{team_funds u32, team_name, team_name_short, ml_skill_level text, base_team_id u16, enable_buy_num, point, team_power, total_price_old, team_resource u32, team_status text} ; ERR_NOTFOUND = no team | team | OBSERVED |
| GET_ML_MYTEAM_GAMEPLAYERLIST | player_list_num i32, player_list[i].{gameplayer_id u32, uniform_number u8/u32, tiredness u8, ml_condition text, injury.* u32, contract_term u32, contract_price_list[3] u32, cards u8, owner_num, games, market_* u32, overall u8, goal, assist u32, is_trade_stop text}, active_user_num u32 | squad | OBSERVED |
| GET_ML_MYTEAM_PLAYER_RATING | rating_num i32, rating_list[i].{gameplayer_id, rating} u32 | ratings | OBSERVED |
| GET_ML_MARKET_CHECKLIST | gameplayer_list_num i32, gameplayer_list[i].{gameplayer_id, market_*, contract_price, owner_num u32, overall u8, is_trade_stop, ml_condition text}, total_gameplayer_num u32 | checklist | OBSERVED |
| ADD/DELETE_ML_MARKET_CHECKLIST | result | checklist +/- id | OBSERVED |
| GET_ML_TRADE_PLAYER | trade_player.{market_price, contract_price_list[3], base_price, contract_price_base, owner_num, active_team_num, games, rating_avg} u32 | market data | OBSERVED |
| BUY_ML_MARKET_GAMEPLAYER | market_price, contract_price, enable_buy_num, team_funds u32 | squad+id, funds-, buys- | OBSERVED |
| SELL_ML_MARKET_GAMEPLAYER | market_price, enable_buy_num, team_funds u32 | squad-id, funds+ | OBSERVED |
| EXTEND_ML_MARKET_GAMEPLAYER | contract_price, team_funds u32 | contract_term+, funds- | OBSERVED |
| GET_ML_MARKET_GAMEPLAYERHISTORY | owner_num, history_num i32, price_history[] u32, market_price(_max/_min) i64 | price history | OBSERVED |
| SET_ML_MYTEAM_BASE/NAME/UNIFORMNUMBER | result (NGWORD/LICENCE/FORBIDDEN non-fatal) | team fields | OBSERVED |
| RESET_ML_MYTEAM | result (FORBIDDEN non-fatal) | new squad, funds 500000 | OBSERVED |
| SEND_ML_GAMEPLAYERS | result (non-NOERR aborts match) | player games | OBSERVED |
| SET_ML_MYTEAM_PLAYER_RATING | result (non-NOERR aborts match) | ratings x100 | OBSERVED |
| GET/SET_GAMEPLAN | gameplan_data_size u32 (=1256), gameplan_data text; ERR_DATANOTFOUND ok | blob per mode | OBSERVED |
| GET_ML_NEWS_LIST | news_list_num u32, news_list[i].{id u32, news_type, news_kind, text, comment, name text, pid u32} | news | OBSERVED |
| SET_ML_NEWS_COMMENT_* | result (non-fatal) | news item | OBSERVED |
| GET_ML_MYRANKING | 6 rank u32 + date | derived | OBSERVED |
| GET_ML_MATCHRECORD | match_record.{win,lose,draw}_num, consecutive_win(_record), avr_get/loss_goal u32 | record | OBSERVED |
| GET_ML_MATCHEXPENSE / MATCHINCOME_INFO | expense / income, prize_income, yellowcard_count, redcard_count, purchase_count, team_funds, fb_bonus, derby_income u32 | finances | OBSERVED |
| GET_ML_EVENTLIST | event_num u32, event_list[i].{event_date u32, event_type, title text, item_list[j].{item_name,item_text}} | history | OBSERVED |
| never-sent list (sec. 0) | n/a | none | OBSERVED |

## Divisions and skill levels

Read 2026-10-02 from `pes13-online.bin` (base 0x400000). Labels as above.

### Enum tables (OBSERVED)

The enum lookup `0x10f96e0`/`0x10f97b0(t, text)` reads static tables: pointer array at
`0x16908f8[t]`, counts at `0x1501a58[t]`. They are populated in the dump (an earlier note that they
read all zero was wrong):

| t | entries (index 0 first) | read for |
|---|---|---|
| 0x61 | BEGINNER AMATEUR STANDARD PROFESSIONAL TOPPLAYER SUPERSTAR | `skill_level`, `ml_skill_level` |
| 0x1d | D5 D4 D3 D2 D1 NONE | `division`, `div_result.newdiv/olddiv` |
| 0x36 | ML_DIVISION_5 .. ML_DIVISION_1 ML_DIVISION_NONE | no lookup anywhere in the image |
| 0x07 | DIVISION_5 .. DIVISION_1 DIVISION_NO | community league division |
| 0x59 | VICTORY VICTORY_DIVISION_UP DIVISION_UP NO_CHANGE_DIVISION DIVISION_DOWN VICTORY_GAIN_DIVISION GAIN_DIVISION | one lookup, 0x668f09 (not followed) |
| 0x1c | LOW_RATE MID_RATE SEMI_HIGH_RATE HIGH_RATE | `manner.disconnect_rate` |
| 0x2f | C B A AA AAA | `manner.manner` |

`D3C`, the only band spelling a recorded session carried, is in none of them, and the client
has no `div` key anywhere in its image.

### Where each is read (OBSERVED)

- `skill_level` (0x61): `CMD_GET_PLAYERINFO` parser 0x5a8970 (`skill_level` 0x5a9114 -> +0x40c,
  `ml_skill_level` 0x5a9451); block player list 0x555c3a/0x555d42; competition player lists
  0x5bb5e8/0x5bba8a; `CMD_WATCH_GAMEADDPOINT` `player_list` 0x5c4728/0x5c475b/0x5c478e (the result
  screen's three copies of the player, one at +0x48). The profile page's label is 0x6be3d0: the six
  literals pick messages 0x2040056..0x204005b, anything else an empty label (the blank observed
  2026-09-30); 0x6bda40 gives the index, unknown read as 0.
- `division` (0x1d): `CMD_GET_PLAYERLIST` `player_data` parser 0x553790 (0x553cb4, entry +0x50);
  the top menu's division rankings 0x63e2c0 (`rank_list`, `div3_rank_list`..`div5_rank_list`, each
  entry's `division`).
- `ml_skill_level` in `CMD_GET_ML_MYTEAM` is stored as text (+0x614), not looked up there.

### CMD_GET_DIVISIONUPDATE (OBSERVED; never sent)

Parser 0x554320, into the singleton `[0x16e9f40]` (accessors 0x5852a0..0x585560): `updated` text
(table 0x64) -> +4; `div_result.newdiv`/`olddiv` text (0x1d) -> +0x30/+0x34; `newrank`/`oldrank`
i32 -> +8/+0xc; `date` u32 -> +0x4c; `rating` i32 -> +0x54 (u16); `div01`, `div02`, `div3A`,
`div3B` i32 -> u16 slots 4, 3, 2, 1 at +0x56; `divcount[0..5]` i32 -> +0x18, with running sums of
entries 4..0 at +0x60; `rankflag[0..1]` i32. The login notice is the vtable at 0x1424c28: 0x5e8b50
shows it when `updated` was YES and both divisions looked up, 0x5e8b90 builds it with
0x5e8ad0(newdiv, olddiv, 0) -> 0x6d17c0. A Master League twin (0x5e8bd0, flag 1, fields +5, +0xd0,
+0xd4) has setters nothing calls.

Nothing calls 0x554320 (no rel32 call, no pointer to it), no code references the command name (only
the kinds table at 0x15e08a0), and a retail login sends `CMD_GET_PRIVATEINFO` and never this (this
server's log). So the notice cannot appear on PC; `updated="NO"` stays the answer.
`CMD_GET_ML_DIVISION(UPDATE)` and `CMD_GET_ML_DIVISIONRANKING(_BYID)` have no code reference either.

### What this server sends (CHOSEN thresholds)

`crates/pes-era-keyvalue/src/pes2013_division.rs`. From the World's rating (Elo from 500, K 32):

| rating | skill_level | | rating | division |
|---|---|---|---|---|
| < 510 | BEGINNER | | < 540 | D5 |
| 510 | AMATEUR | | 540 | D4 |
| 570 | STANDARD | | 620 | D3 |
| 650 | PROFESSIONAL | | 720 | D2 |
| 750 | TOPPLAYER | | 840 | D1 |
| 870 | SUPERSTAR | | | |

Sent on `CMD_GET_PLAYERINFO` (`skill_level`), `CMD_GET_PLAYERLIST` (`division`), the block player
list and `CMD_WATCH_GAMEADDPOINT` (`skill_level` of the rating after the match). A Master League
club's `ml_skill_level` (`CMD_GET_ML_MYTEAM`) is the same names by league points: 15, 45, 90, 150,
240. `CMD_GET_PLAYERINFO`'s `ml_skill_level` stays `BEGINNER` (its ML record is not filled from the
club). `manner` is the table entry at this server's index (3 -> AA) and `disconnect_rate` follows
the share of matches finished (95% and up LOW_RATE, 90 MID_RATE, 80 SEMI_HIGH_RATE, else HIGH_RATE).
`ML_DIVISIONRANKING(_BYID)` answer the `CMD_GET_ML_RANKING` shape over the asking club's ML
division (league points 15, 45, 90, 150 for divisions 4 to 1) with `ml_division` in table 0x36's
spelling.

### The top menu's division rankings and the ranking table's band (read 2026-10-02)

- `CMD_GET_TOPMENU_INFO` (HTTP `TOPMENU`), reader 0x63e2c0: `rank_list_num`, `rank_list[i]`,
  `error_div1_rank` (table 0x64), `div3_rank_list(_num)`, `error_div4_rank`, `div4_rank_list(_num)`,
  `error_div5_rank`, `div5_rank_list(_num)`. Each element: `name`, `rank`, `pid`, `division`
  (table 0x1d) and `is_restricted` (table 0x64). No list is named for division 2. INFERRED from
  the flag's name: `rank_list` is division 1's.
- The widget that shows them (0x6da480) draws ranks 1 to 5 only (0x6da570), titles itself by the
  client's division index through the switch at 0x6db5a4 (0 "Division 5 Rankings" .. 4 "Division
  1 Rankings", message ids 0x1f70096, 0x1f7001a, 0x1f70019, 0x1f70018, 0x1f70017), shows
  "Unable to access database." (0x20f000c) on its error flag and "Unable to obtain Ranking Data."
  (0x1fa0074) for a list with no rows.
- The client's division index is table 0x1d's order everywhere it was found: that switch, and the
  division notice indexing its texts at 0x6d185c through the table at 0x1441d3c (Division 5, 4, 3,
  2, 1, then "Open Division", 0x1f70165). A menu's own option list at 0x143f4d8 runs the other way
  (Division 1 first) and is display order only.
- `CMD_GET_RANKING`'s column 9 (row `+0x1c`, a byte) defaults to 5 when empty (0x6339ed), which is
  table 0x1d's `NONE` ("Open Division"). INFERRED: the column is that index.

What this server sends: the top-menu document is built from the stored standings
(`pes_era_keyvalue::pes2013_division::top_menu_document`, served by `pes-server`'s
`ml_documents` when a database is configured): each list holds that division's five best-rated
PES 2013 players (the World's rating, the division bands above; CHOSEN order: rating, then pid),
`is_restricted` `NO`, every `error_div*_rank` `NO`. Without a database the static empty
document is served as before. `CMD_GET_RANKING`'s column 9 is the rating's division index
(`division_index`), no longer a fixed 5.

### The Ranking Match ranking's order (read 2026-10-04)

- `CMD_GET_RANKING`'s query builder (0x634100) sends `type=` from the task's `+0x188`, and only
  when it is one of the seven bytes 1 to 7 at 0x14312a8. The task starts with sort index
  (`+0x184`) 0 and `type` 6 (0x633f93), and 0x633880 maps a sort index 0..6 to `type` through the
  pairs at 0x1431274: 0->6, 1->2, 2->3, 3->4, 4->1, 5->5, 6->7. Indexes 7, 8 and 9 are the own
  position, the next page and the previous page (0x63416b..0x6341dc).
- The ranking screen's Sort menu (0x6d4040, seven entries from 0x144203c) lists Rating
  (0x2020010), Wins (0x1f70008), Draws, Losses, Matches (0x1f70006), Consecutive Wins (0x1f7004e)
  and Win Rate (0x1f90071). INFERRED: menu entry i is sort index i (the write of the index was not
  found); entry 0, Rating, then gives `type` 6, the task's default, and the rest 2, 3, 4, 1, 5, 7.
- The help text says Ranking Match results "affect your Rating which are reflected on your
  overall Online Ranking" (0x790044) and "Ratings will ultimately be reflected on your Online
  Ranking" (0x790047).

What this server does: PES 2013's ranking is ordered by the requested `type`, rating when the
player has not sorted it, and the rank a PES 2013 record or profile shows is the rating order's
(`pes_world::records::RankOrder`). Ties fall back to the points order, then the profile id
(CHOSEN). Consecutive Wins is the current run (CHOSEN). Other titles keep the points order.

### Where `CMD_GET_RANKING` goes: the `RANK` url (read 2026-10-05)

Live (2026-10-05): Gallery > Results > "Overall Ranking Match Rankings" logged in (the usual
`MSG_REQAUTH` .. `CMD_GET_JOINEDCOMMULIST`, then `CMD_SEND_IPANDPORT_NTL` and
`CMD_GET_FRIENDLIST`) and then sat on a spinner for over a minute; every request in the trace had
its reply and `CMD_GET_RANKING` never reached the server. Read from the client, all static
(`pes13-online.bin`):

- Start modes `0x13`, `0x14` and `0x15` all log in through the same child as Ranking Match
  (`0x5ecc90`: modes `0xc`, `0xd`, `0x13`..`0x1a` give type 1 to `0x10f7440`). The login scene
  `0x9511` (vtable `0x1425790`, update `0x5ed0e0`) then returns 2 and the start-mode object's
  next scene (`+0x10c`, set by `0x53c5b0`) follows: `0x8732` for `0x14`, `0x823` for `0x13`,
  `0x872` for `0x15`. Its other exit (no message 3 from the child) empties the url list
  (`0x53e260`) and returns 3.
- Scene `0x8732` (factory `0x5ed7b0`, vtable `0x1425b00`, base ctor `0x5ed420`, update
  `0x5edb20`) runs its ranking task at `+0x188` (ctor `0x633ef0`, vtable `0x1431290`) in state 0.
  The task's step `0x634d50` builds in step 1 through `0x634100` and stays in step 1 every frame
  until the builder succeeds.
- The builder reads the url list (`[0x16e98e8]`, a vector of `{kind, ..., std::string url}`
  records of 0x20 bytes) for kind index 0 through `0x53e1d0`, and runs `strlen` on the result
  with no null check (`0x634204`). `0x53e1d0` returns null for a kind the list lacks. The list
  is filled by the `CMD_GET_URLLIST` reader `0x54fdc0`, which turns each `type` into an index
  through enum table `0x62` (names at `0x1690828`: 0 `RANK`, 1 `PC_SPEC`, ... 17 `RECORD`, 18
  `P2PMATCH`, ... 45 `TOPINFO`; an unknown name becomes `0x2e`). This server's list had no
  `RANK`. Other callers of `0x53e1d0` null-check (`RECORD` at `0x12adbbd`, `P2PMATCH` at
  `0x10f3cfd`, `BANNER`, `CUP`); this one does not. INFERRED: that read is what stopped the
  screen; whether the fault was swallowed into the spinner was not traced.
- The request carries `uri` (that url, sent only when non-empty) and `data`
  (`type=..&division=..&from=..&records=100&pid=..&flag=..`), named `CMD_GET_RANKING`
  (`0x634e49`). The command is in no group of the kinds table, and the network library's
  dispatcher gives it a handler of its own (name compare at `0x10fa9ee`, ctor `0x12e3710`,
  vtable `0x15312a4`, a 0x10100-byte object). The handler requires `uri` and `data`
  (`ERR_CLIENT_OPTFORMAT` otherwise), hands them to the HTTP base (`0x10e1b20`, step
  `0x10e1970`: url at `+0x90`, body at `+0xac`, a 64 KiB receive buffer), and writes the reply
  itself: `result="NOERR", ranking_data="%s"` around the fetched body (`0x12e36a0`, format
  `0x14fd4b8`; an empty body gives `""`), or `result="ERR_CLIENT_SENDFAIL", ranking_data=""`
  (`0x12e3660`). So the lobby connection never sees `CMD_GET_RANKING` from this client; the
  table is the HTTP body, unwrapped. That the fetch is a POST of `data` is INFERRED from the
  call shape, the same as the `CMD_COMMON_HTTP` commands, whose POSTs were observed.
- Mode `0x13` (Online Record) opens scene `0x823` (factory `0x5fd270`, vtable `0x1429408`,
  update `0x5fd230`), which runs the player record scene `0x832` on the player's own pid. Mode
  `0x15` (Results from last 20 online matches) opens the menu `0x872` (`0x5fae50`, items
  `0x8721`, `0x8722`, `0x8723`), whose children build their requests through `0x686990`, the
  task that sends `CMD_GET_GAMERESULTS` (`0x687f31`, a `CMD_COMMON_SENDRECV`). Neither path reads
  the url list (no `0x53e1d0` call in either), so neither goes through the `RANK` gate.

What this server does: the PES 2013 url list names `RANK` (`/pes2013/ranking`), and that path
answers the posted query with the table `crate::match_records::ranking_2013_text` renders, ordered
and paged as the lobby's `CMD_GET_RANKING` would be, from the stored standings of PES 2013
players (`ranking_document_2013`). The table holds no `"` or `\`, since the client puts it inside
a quoted value it parses.

## The commands answered from their name alone (re-read 2026-10-02)

The gap report (`crates/pes-era-keyvalue/tests/gap_report.rs`) counted 122
commands the catalog answered from their name alone. Each was read in
`pes13-online.bin` by the method of "Re-read 2026-10-02" above: every copy of
the name and every reference to it, then each builder's callers and each
reply reader. OBSERVED unless marked.

### Never sent, or not reachable on PC

- 42 names have no reference but the command-kind and dialog tables (no
  mid-string pointer, no `CMD_`-less or UTF-16 copy): the community league,
  team, card-list, ranking and room/match-list vocabulary
  (`GET_COMMU_ASSISTRANKING`, `_CARDLIST`, `_COMPERANKING`, `_COMPERESULT`,
  `_GOALRANKING`, `_LEAGUEENTRYCELLINFO`, `_LEAGUELIST`,
  `_LEAGUE_MEMBER_COUNT`, `_MEMBERRANKING`, `_PASTLEAGUELIST`,
  `_PASTLEAGUERESULT`, `_TEAM`, `_TEAMLIST`, `_TEAMRANKING`, `_TEAMRESULTS`,
  `SEARCH_COMMU_BYRANKING`, the five `REQWATCHL_COMMU_*`), the bare
  `REQWATCHL_ROOMPLAYERLIST`, `GET_COMPLG_DIGESTLIST`, the non-NTL
  `GET_COMPLG_PLAYOFF_MATCH`, `GET_DIVISIONUPDATE`, `GET_FRIENDREQ`,
  `GET_WEEKLYRANKINGDATELIST`, and Master League's `GET_ML_COMPE_GAMEPLAYERLIST`,
  `_DIVISION`, `_DIVISIONUPDATE`, `_GAMERESULTS`, `_MARKET_ENV`,
  `_MYTEAM_EVENTLIST`, `_MYTEAM_GAMEPLAYERLIST_OLD`, `_MYTEAM_HISTORY`,
  `_REGULAREVENTLIST`, `_TEAM_TYPE_REVISION`, `_TRADEHISTORY` and
  `SEARCH_ML(_ALL/_LEAGUE/_NATIONAL)` (`0x916077`, against `_ALL`, is
  instruction bytes).
- Not reachable: `GET_COMMU_MEMBERSRESULTS` (builder `0x563000` has no caller
  or pointer), `GET_FRIEND_PES_INFO` (session slot 4: builder `0x557d80`, poll
  `0x556e80` and parser `0x5598f0` have none), `GET_AVATAR` (no builder; a
  one-entry table `0x153e3e8` the message splitter `0xca94c0` searches is its
  only other reference), `GET_GAMEADDPOINT` (only state 3 of the post-match
  unit `0x689a90` sends it, and nothing sets that state; INFERRED).

### Read for `result` alone, or not read at all

`crate::catalog::PES2013_READ_FOR_RESULT_ALONE` lists them with each reader.
The in-game machine `0x6460f0` reads `result` only after every report (state
2, `0x647a85`; anything else sends `CMD_SEND_ABNORMALEND` and abandons). The
other senders: `LEAVE_GAME`, `SET_GAMESIDE` and `SET_TEAMDATALOADED` from the
entry scene (`0x61ba60`, compare at `0x61bb71`); the quick-match owner's
`SET_GAMEMEMBERENV` (`0x6305c7`) and `SET_GAMEMEMBER` (`0x6301c7`); the forfeit
pair from the quick-match and team-rank machines (`0x62e704`, `0x6a4224`,
`0x6a1ca9`, `0x6a1da0`; `0x62e763` and `0x6a4283` read nothing);
`CANCEL_DECIDE_QUICKMATCH` (`0x62caf0`), both `QUICK_GAMEBEGINNING_HOPE`
(`0x62bc80`, `0x62bd60`), `SEND_P2PFAILED` (`0x6208af`), `SEND_P2PSTATUS`
(`0x621f0f`) and `SEND_ALIVE` (handle `+0x290` never read) read nothing; the
community and competition mode jobs (`0x57cef0`, `0x57d120`, `0x66d9f0`,
`0x683290`) and `GET_COMPLG_PLAYOFF_PLAY_OK` (`0x5b1c90`) discard the reply;
`SET_MYPES` (`0x66d7a0`), `CHECK_CHEAT` (`0x66d480`), `SET_KONAMIID`
(`0x649c90`), `CHECK_STRING` (`0x64a870`, which compares with
`ERR_INVALIDLETTER`) and `WATCHEND_LOBBY_MATCH_LIST` (`0x686180`) are jobs the
scene tests through slot 5 (`0x589860`) only. The gate phase's six commands all
tag `svrtype="GATE"` (the login scene's second `GET_URLLIST` at `0x54a38f`
too), and `GET_PRIVATEINFO` `svrtype="ACCOUNT"` (`0x63171e`); the report now
classifies them there.

### Read for fields, and now answered

| command | reader | what is sent |
|---|---|---|
| GET_IPANDPORT_NTL | `0x54f970` (room join), `0x58d5d2..0x58d621` (ping object) | `result` alone, by choice: see "CMD_GET_IPANDPORT_NTL" below |
| GET_MATCHID | `0x644b60` | `match_id`, room and result count (CHOSEN) |
| GET_QUICKMATCHNUMBERS | `0x620d30`, `0x5c9690` | the scene's three counts and Master League's two, zero (SEAM) |
| GET_KONAMIID | `0x64a030` | the id `SET_KONAMIID` kept; the password is not kept |
| REQWATCHL_LOBBY_MATCH_LIST | `0x6262f0` | empty, in shape (SEAM: no match in play is kept) |
| GET_UNLOCKEDWINCOMPLETELIST | `0x64afd0` | `unlock_data_list_num=0` (SEAM) |
| community reads (16) | `0x563940` .. `0x565390`, `0x61c060` | `crate::pes2013_commu_reads` |
| competition views (8) | `0x5b51d0`, `0x5b8230`, `0x5c0950`, `0x5bfed0`, `0x5beb40`/`0x5bf090`, `0x5ba080`, `0x5b8970`, `0x5b9030` | `crate::pes2013_compe_views` |
| GET_ML_COMPE_PRIZE | `0x677eb0` | every required field; a bare reply was fatal to Master League |

Corrections: `0x645f60` is not a shared reply parser (as `reply-parsers.txt`
has it) but the `CMD_WATCH_INJURYGAMEEND` push's `win_side` reader; table 0x16
holds `VICTORY`..`NON` and table 0x17 the 124 cup identifiers (`trophy`).

Left: `GET_COMMU_INDUCEMENT` (any reply ends its job; its record reader
`0x59b450` builds its field names at run time, so the fields were not
recovered) and `SEND_NOTICE`'s session-module reader (the room barrier's
`0x6a6dc0` reads nothing). The session reader was read 2026-10-04: `0x5572b0`,
`result` alone against `NOERR`; it is now listed with the commands read for
`result` alone.

`CMD_GET_COMMU_INDUCEMENT`, re-read 2026-10-04 (READ unless marked). The
reply handler `0x63df40` reads `commu_info` (key `0x1431950`) through
`0x59b450` with count 1 and, when that succeeds, copies 0x21c bytes of the
result into its object at `+0x180`. `0x59b450`, per element: builds
`commu_info[i]` from `"["`, the index and `"]"` (`0x59b555` .. `0x59b5be`),
reads that element as text (`0x588e50`, `0x59b6f7`), parses it
(`0xce5180`), and runs the table codec `0xce5bc0` with a descriptor that is a
lone terminator (`0x59b84a` .. `0x59b871`), so no field of the element is
read by a literal name there. It then loops seven times (`0x59b9d0` ..
`0x59bc40`) building further keys from `"["`, `"]"` and `"."` around names
held in five run-time strings, looks one value up in enum table 0x64
(`0x10f96e0`, `0x59bc60`), and reads a member list through `0x59a960` (the
`member_list` reader: `pid`, `npid`, `name`, `contribution_prize`,
`team_match_nice_num`, `is_login`). The strings next to these in `.rdata`
(`0x1418150` ..) are `commu_info`, `"."`, `"["`, `"]"` and the tally names
`match_count`, `win_count`, `lose_count`, `draw_count`, `win_average`,
`possession_average`. The keys themselves are not literals anywhere, so
static reading stops here: the next step is a live trace of the key
arguments of `0x588e50` and `0x587660` while a client asks
(a gdb session). INFERRED: 0x21c bytes is the size of the
community record `0x59e910` fills, so the reply is a community with its
members. It is not the recommendation shown after a match (next section): no
client sent it in any session of the gate's log. Still answered with `result`
alone.

Which screen sends it (READ 2026-10-04, second pass): the request (no
fields) is built only by the task at vtable `0x1431990` (update `0x63e080`,
`0x63e0d0`), constructed only by scene `0x1121` (class `0x14276f0`, ctor
`0x5f55c0`, case `0x1121` of the network scene factory `0x5c5f98`). That
scene's update (`0x5f5220`) runs three tasks in turn: this one (success to
state 6, failure to state 2), then `CMD_GET_TOPMENU_INFO` (`+0x528`, the
top-menu division rankings) and `CMD_GET_INFORMATIONLIST` (`+0x6ac`, the
news, on the gate), so INFERRED it is the online main menu. Its init
(`0x5f5170`) starts at state 2, skipping the inducement, when the 8-byte
object at `[0x16e9fa4]` (made by `0x55bf50`, freed at `0x55c81b`) exists and
its first byte is set, and then sets that byte: the request is meant to go
out once per that object's life. On a NOERR reply state 6 shows a dialog
(`0x57b800(0x65, ...)`, `0x5f5475`); once it is answered with the object
present the 0x21c-byte record is copied into the object (`0x63dd30`,
`0x58f360`) and scene `0x115` opens. The live trace is
a local client-run script; to reach the run-time keys the reply
must carry one `commu_info` element, since with `result` alone the reader's
first read fails and builds nothing.

### The community recommendation after a match (read 2026-10-04)

OBSERVED live (two retail clients, both members of community 3, two
Multi-player Free Matches): after each match, on the way back to the session
screen, each client sent `CMD_GET_COMMU_CARD` with `plist=[the other
player]` (00:59:27 and 00:59:35, 01:32:45 and 01:32:54 UTC) before its
`CMD_LEAVE_GAME`, was answered with community 3's card, and showed "This
Community has been recommended by <the other player>. Would you like to join
this Community too?" with Owner's Language Any, Membership Numbers 2, a blank
name and a spinner. `CMD_GET_COMMU_INDUCEMENT` was never sent.

READ (addresses in the dumped image, va = dump offset + 0x400000;
`tools/xref-pe32.py` maps this dump through its stale section headers and is
0xc00 off in `.text`):

- The dialog's text is message `0x2c7009b` ("This Community has been
  recommended by %s.", pushed at `0x6d6d5f`) and `0x2c700e2` ("Would you like
  to join this Community too?", `0x6d6e8d`), both in the dialog's set-up
  `0x6d6cb0` (vtable `0x1442480`). Its constructor `0x6d6ff0` copies a
  `std::string` (the recommender's name) and the 0x150-byte card record:
  `commu_id` +0, `lang` +4, `member_num` +8, `commu_name` +0xc (0x4d bytes),
  `commu_description` +0x5a (0xf5 bytes), as the card's record reader
  `0x638e60` stores them. The set-up shows the name and description unless
  `0x57f010` says otherwise, and `0x57f010` is `return false` on PC.
- The dialog is built only by `0x5ef440` (slot 0xb8 of the post-match screen's
  vtables `0x14262f0` and `0x14263c0`), from that screen's card object
  (`+0x188`; `pname` at `+0x318`, `pid` at `+0x358`, the record at `+0x360`).
  The card object is constructed only there (`0x6396f0`, from `0x5ef7b6`), so
  `CMD_GET_COMMU_CARD` exists for this dialog alone.
- The screen's state machine (`0x5ef9b0`, slot 0xa0, state byte `+0x139`):
  state 0 skips everything when the mode at `*0x16e98c4` is 1, 2, 3, 8, 9 or
  10; state 1 lists every other player of the match (`0x5844e0` per slot
  1..8, skipping the player's own pid, `0x54d450`) into the card's `plist`
  (`0x6397d0`); state 2 runs the card (`0x57c100(card, 3, 0x66, 1, 1, 0)`);
  state 3 shows the dialog; its answer (`0x5ef690`) joins the community on
  Yes (`+0x4b0`, `0x639ae0`, state 4) and otherwise ends (0x65).
- Nothing on that path compares the card's community with the player's own.
- A card whose `result` is not `NOERR` is a failed task (`0x589860` ->
  `0x589650`); `0x57c100` sends a failed task to the third state, 0x66, and
  its last argument, 0, is the flag that would show an error dialog
  (`0x57c020`, phase 2 skips phase 3, `0x57bf40`). 0x66 returns 4 to the
  base screen (`0x57ca15`), which only differs from 3 when a disconnect is
  pending (`*0x16e9998`). So `ERR_DATANOTFOUND`, the client's own name for
  this command's refusal, ends the screen quietly with no dialog.

What this server does: the card is the first listed player's community the
asker is not already in, a World group before a home city, and
`ERR_DATANOTFOUND` when there is none (`pes_world::world::clans`,
`crate::pes2013_commu`). Two members of one community are no longer offered
it after a match together; a player outside it still is. Open: why the name
was blank while the card carried `commu_name`; a local client-run script
prints the name the set-up reads. Read 2026-10-05: the dialog constructor
(`0x6d6ff0`) copies the recommender's name to `+0x154` and the 0x150-byte
record to `+0x170`, and the set-up (`0x6d6cb0`, with `0x57f010` false)
puts `+0x154` in widget 0 (the "recommended by %s" line), the record's
`commu_name` (`+0x17c`) in widget 2, its description (`+0x1ca`) in widget
10, `member_num` in widget 5 and `lang` through `0x6d6be0` in widget 7. The
card reader (`0x638e60`) stores `commu_name` with a 0x4d-byte copy
(`0x4dd200`) at the record's `+0xc`. Nothing here blanks a name the reply
carries, so the run must show what the record held: the spec's break at the
set-up prints `+0x17c`.

### CMD_GET_IPANDPORT_NTL: what its fields feed (read 2026-10-02)

OBSERVED live (two retail clients, 2026-10-02): answered with the asked
player's `pid`, `ntl_nat_type` and three addresses from the World's peer
lookup, a room match hung at "Establishing communications" on both clients;
answered with `result` alone it plays. It is answered with `result` alone
(`crate::pes2013_menu`, `IPANDPORT_NTL`).

OBSERVED (static), every reader of the fields:

- The room join (machine state 5 after `CMD_JOIN_ROOM`, `0x624262`, `pid` =
  the room's owner from the client's own room list, `0x582f50`) and the menu
  task `0x591740` both read with `0x54f970`. The menu task registers
  `CMD_WATCH_EMERGENCY` and `CMD_WATCH_IPANDPORT_NTL` on `svrtype="MENU"` and
  hands each `CMD_WATCH_IPANDPORT_NTL` push to the same reader (`0x59190c`).
  `0x54f970` needs `ntl_nat_type` (u32), `host_addr`, `reflexive_addr`,
  `relayed_addr` and `pid` (u32), and the Multiplayer object `[0x19e8648]`;
  missing any, it does nothing more. With all of them it takes the
  reflexive address (`0x10f9600`: family 1 gives port and IPv4), builds a
  `sockaddr_in` (`0x10d9070`, family 2) and calls `0x10da600` on the
  Multiplayer object (`0x54fd48`).
- `0x10da600` is a ping: it advances a sequence byte (`+8`, modulo 10),
  writes a 0x14-byte record (sequence, a timestamp, the own slot `+0x48f4`)
  and sends it through `0x10da1c0` on the Multiplayer socket (`+0x1b0`) to
  that address, keeping the send time in a ten-entry ring at `+0x40`. Its
  other callers are the lobby's ping object (`0x58d205`, below) and the
  quick-match code (`0x62c62e`, `0x10ea53d`, `0x10ed830`), which pings each
  member after `MSG_QUICK_MATCH_MEMBER_NOTICE_NTL`.
- The other reader, `0x58d5d2..0x58d621`, belongs to an object (vtable
  `0x140ff0c`, ctor `0x58dc20`) made by `0x5dfba0` from scene entry
  `0x5dff30` (registry `0x1422e48`). It reads the same fields, then pings
  with `0x10da600` (`0x58d205`) and reads the result back (`0x10d8960`). It
  measures latency.
- The match's peer-to-peer setup does not read this reply. NTL's AddPeer
  (`0x10e3030`) walks a member list (`+0x34` -> `+0x60`) and for each record
  adds the peer with its sign (record `+8`, 16 bytes) and NAT flags (`+0x1c`)
  through the NTL vtable `+0x48`, then its three candidates (`+0x20`,
  `+0x34`, `+0x48`, 0x14 bytes each) as 0x100, 0x200 and 0x400 through
  `+0x4c` (`docs/pes2013-ntl-handshake.md`).

So the fields only drive latency pings over the game socket. Nothing found
needs them to connect a match, and the room join carries on without them
(INFERRED from the reads above; no invitation or relay path reads them
either: the invitation join, `CMD_JOIN_INVITEDSESSION`, is unreachable on
PC). The cost of `result` alone is a ping the client does not take, which
INFERRED means a room's ping indicator without a measurement.

Not settled: why the ping broke the match. INFERRED candidates: the owner
received an unsolicited packet on its game socket from a peer it had not
been told about (Konami's server presumably pushed `CMD_WATCH_IPANDPORT_NTL`
to the owner as well, so both sides pinged, as the fixed-binary era's
lookup tells the looked-up player), or the ping itself disturbed the
socket's state ahead of the NTL handshake. Serving the fields again needs
that answered first, by a run that watches the owner's game socket.


## Community season rankings and records (read 2026-10-02)

Read in `pes13-online.bin` (base 0x400000) with objdump; message ids resolved
in `img/dt05_e.img` (section << 16 | record). OBSERVED unless marked.

### What an empty reply shows

| page | command | reader | empty reply shows |
|---|---|---|---|
| Season Rankings (all four boards) | `OVERALLRANKING`, `TEAMRANK_TOP100`, `TOTALOVERALLRANKING`, `PLAYEREVALUATIONRANKING` | `0x564740`, `0x564a20`, `0x564f00`, `0x564cc0` | "Unable to obtain Ranking Data." (`0x1fa0074`) |
| Season Records > Results by Season | `SEASONRESULTLIST` | `0x564020` | "Data not found." (`0x3df0017`) |
| Season Records > Group Completion Data | `TEAMCOMPLETEINFO` | `0x564450` | "Unable to access database." (`0x20f000c`) |

- The rankings scene's request object (`0x572810`) picks the command by mode
  `+0x194` (0 overall, 1 top 100, 2 total overall, 3 player evaluation). It
  sends `commu_type` from the community service's `+0x2049c` (enum table 0xb:
  `DEFAULT_COMMU`, `OWNER_COMMU`) and, for a home city (`DEFAULT_COMMU`),
  division index 5 of table 7 (`DIVISION_NO`, `0x5728d6`).
- Every reader succeeds on a count of 0: the list reader `0x5a01f0` returns
  true at once (`0x5a0278` -> `0x5a07e4`). The scene then copies the rows
  (`0x573610`: counts at service `+0xde6c`, `+0x102f8`, `+0x1555c`,
  `+0x12780` by mode) and, with none, goes to state 14 (`0x5739e0`), which the
  jump table at `0x573b30`/`0x573b5c` sends to `0x573a79`:
  `0x573820(0)` shows `0x1fa0074`. `0x573820(1)` shows `0x1fb00d2` (the
  "unexpected problem" dialog) for a total-overall request that failed. So an
  empty board and a failed one read the same on screen; only a row avoids it.
- Results by Season: `0x579870` copies the rows; with none the step function
  (`0x579a20`, table `0x579b10`) goes to state 7, `0x579aef` -> `0x579820`,
  which shows `0x3df0017`. Right while no season has ended.
- Group Completion: the reader stores `league_num` (`+0xb210`), sets a flag
  (`+0xddd8`) when `team_list_num` is 0, requires a non-empty `league_name`,
  then reads `team_list`. The scene (`0x57a300`, state 1) calls `0x57a180` on
  that flag: on the first page (no page object at `+0x188`) it shows
  `0x20f000c` (the message id at `0x15e046c`); on later pages it steps to the
  next league instead. After a page with teams it shows the same message when
  `league_num` is below its page counter `+0x2ef0` (`0x57a384`), which counts
  up to 20 leagues (`0x57a217`) and wraps. INFERRED: `team_list` lists every
  team of the league with the member who completed it (an entry is `pid`,
  `name`, `team_id`), and `league_num` is the number of leagues (enum table
  0x28 has 20: `PREMIER`, `LIGUE1`, `CELIE_A`, `EREDIVISIE`, `LIGA_ESPANOLA`,
  `PORTUGAL`, `BRAZIL`, `EMPTY_ORG`, `WE`, `J_LEAGUE_1`, `J_LEAGUE_2`,
  `LIBERTA`, `LIBERTA_2013`, `DLC_A`, `DLC_B`, `OTHER_EU`, `UEFA_NATION`,
  `CAF_NATION`, `AMERICA`, `AFC_NATION`).
- Read 2026-10-04: `league_category` is the scene's league index `+0x2ef8`
  (0..19, wrapping, `0x57a180`) through table 0x28; the community is the
  current one. Each `team_list[i]` is read by `0x59f990` (`pid`, `name`,
  `team_id`, 0x70 bytes from `+0xb218`) and copied by `0x579d50` into a row
  (`0x576eb0`, 0x74 bytes): team, pid, name, a flag set when `pid` is not 0
  and another when it is the viewer's own; selecting a row with the first flag
  set offers "User Details" (`0x6b80e0`, `0x1f7002e`). So a page lists every
  team of its league, a locked one with `pid` 0 (READ, superseding the
  INFERRED above). The help text says what unlocks one (`dt05_e.img`
  `0x79008c`, `0x790098`, `0x7a008f`, `0x790096`): "A team is unlocked every
  time a member of your Community wins a match using a new team", wins "in
  Ranking Match", and the page shows "the names of the members who actually
  unlocked them"; the completion rate is the share of "all those available in
  Ranking Match".
- What this server does (`crate::pes2013_commu_completion`): every Ranking
  Match win (a result the World ranked, whose line carries the side's team
  from `CMD_SET_GAMETEAM` and its finish) is kept for the winner by team, with
  the time of the first such win (CHOSEN). A community's unlocked teams are
  its current members' wins, each credited to the first. `complete_num` on the
  community record and in a member's `CMD_GET_COMMU_CONTRIBUTIONRESULT` count
  them (INFERRED from the names). SEAM: the leagues' teams are not known (the
  client takes them from its own install; the category-to-team table there is
  not read), so every page stays empty and shows "Unable to access
  database.", and `team_complete_rate` is 0. A league's teams given to
  `set_league_teams` fill its page.
- Read 2026-10-04 (second pass): the client never maps a category to teams
  itself (the builder `0x5643e0` is the only user of enum table 0x28), so
  the server's list is what a page shows. The teams are in the operator's
  install: `img/dt04.img` (AFS) entry 34, ESYS-zlib, a container of 23
  tables of u16 team ids padded to four bytes (count, 8, then offset, size,
  `0xfffffff0` per table). The client keeps its team groups at
  `+0x28 + 8 * group` of its database object (`0x1186450`, membership
  `0x1186570`), builds composites from them (`0x1186cd0`: `0x1d` = 2 and 3,
  `0x1e` = 5 and 6, `0x21` = 0 to 4, `0x22` = 7 to 17 with `0x18`, `0x1b`,
  `0x1c`), and names a team's group in `0x51bcc0`: 0 Europe, 1 Africa, 2
  and 3 the Americas, 4 Asia-Oceania, 7 to 15 the English, French,
  Italian, Dutch, Spanish, Portuguese, Brazilian, "PES League" and "WE
  League" competitions (names through `0x72d470`), 16 "Other European
  Teams", `0x24` "Other Latin American Teams", `0x1e` "Classic Teams". Entry
  34's tables hold exactly those (table 7 the English clubs, 16 Bayern and
  Anderlecht), so table `i` is group `i` (INFERRED from the agreement). Team
  ids match entry 31's 341 team records (1460 bytes each, names in 16
  languages, the id the last u32). The category-to-group table is INFERRED
  by name (`pes2013_commu_completion::CATEGORY_GROUPS`): enum 0 to 8 =
  groups 7 to 15, `OTHER_EU` 16, `UEFA_NATION` 0, `CAF_NATION` 1, `AMERICA`
  2 and 3, `AFC_NATION` 4, `LIBERTA` 18 (34 Latin American clubs no other
  group holds, the weakest row), and the J. League, `LIBERTA_2013` and DLC
  categories empty. Built: `[pes2013] game_dir` reads the groups at start-up
  (`pes_gamedata::pes2013`) and fills every category but those five.
  `team_complete_rate` stays 0: its scale on screen is not read.
- Read 2026-10-05: the scale. The season results scene takes the
  standing's `team_complete_rate` (the standing reader `0x5a4950` stores it
  at the record's `+0x6c`) as an integer and divides it by the double 100.0
  at `0x1544648` (`0x5a9ca0`), and the Season Results screen prints it
  under "Group completion rate" (`0x2bc02c2`, set up at `0x6bca0b`) with
  `%3.1f%` (`0x6bcbf0`, text `0x2bc02f8`). So it is hundredths of a
  percent: 5000 shows "50.0%". Built: the unlocked share of every team of
  every category the install gave (`completion::complete_rate`, CHOSEN as
  "all those available in Ranking Match"), 0 without an install.

### What this server sends

`crates/pes-era-keyvalue/src/pes2013_commu_standings.rs` and
`pes2013_commu_reads.rs`. CHOSEN: a community's record is its members'
versus records summed (3 points a win, 1 a draw, one season), an owner
community's division climbs from `DIVISION_5` at 30, 90, 180 and 300 points
and a home city's is `DIVISION_NO`; the boards list every known community of
the type (and division) asked for, so a server with one community shows it.
Group Completion: see above; a page lists its league's teams when
`[pes2013] game_dir` names the install, with `league_num` 20.
