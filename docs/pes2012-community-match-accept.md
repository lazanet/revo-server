# PES 2012 community match: what the client does when the challenged player accepts

Read from the PES 2012 client (dump `pes2012.dump`, image base 0x400000, all addresses are
virtual addresses; Ghidra project `PES2012/ghidra/proj`). Status words: READ is taken from the
decompiled code, INFERRED is a conclusion from READ facts with no client run behind it.

Observed symptom (OBSERVED, live run): player B sends `CMD_REPLY_COMMU_MATCH {match_id:102,
reply:"YES"}`, gets `result:NOERR`, the server pushes `CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST`, and
233 ms later B's client sends `CMD_LEAVE_ROOM` by itself and shows "Match has been Cancelled.".

## Result

The cancel is client-side and is decided from B's cached playable-match list, not from the
`CMD_REPLY_COMMU_MATCH` reply. After B answers YES the client keeps B's invitation scene in a
waiting state and, every time a `CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST` reply or push is
parsed, looks up `match_id` in the new list. If the match is missing, or its `apply_receive` is
`FALSE`, the scene marks itself cancelled and shows message 0x2000023. A server that settles the
challenge on the reply and then pushes a list without that match (or with `apply_receive`
`FALSE`) produces exactly the observed behaviour. INFERRED as the cause of this run, because the
pushed list was not inspected against this rule; the rule itself is READ.

What the server must do: keep the accepted match in B's playable list with `apply_receive`
`TRUE` (and A's `room_id`) for as long as B should stay in the scene, i.e. at least until the
match starts or is really cancelled.

## 1. Reply handlers and the keys they require

Every command reply goes through one generic reader, `FUN_005c4080` (0x5c4080): it reads
`result`; `NOERR` is success, any other value is recorded as that command's error and the
command's own parser is not run. No other key is read from any of the replies below except where
listed.

| command | send site | reply parser | keys required in the reply |
|---|---|---|---|
| `CMD_APPLY_COMMU_MATCH` | 0x550720 sends `match_id`, `room_id`, `recv_timeout`=500 | poll 0x54bd00 | `result` only. Stores 1 (NOERR) or 2 (error) at +0x24154 (READ) |
| `CMD_REPLY_COMMU_MATCH` | 0x5507d0 sends `match_id`, `reply` = `YES` or `NO` (literals at 0x143c0f8/0x143c104) | poll 0x54bd80 (inline copy in 0x68cd80 case 2) | `result` only. Sets the byte at +0x241e0 to "result is NOERR" (READ) |
| `CMD_CANCEL_COMMU_MATCH` | 0x550890 sends `match_id` | poll 0x54bdf0 (mailbox id 0x1d, flag +0x2426c) | `result` only |
| `CMD_WATCH_COMMU_MATCH` (push to the challenged player) | 0x550b30 arms it | parser 0x550ba0, element reader 0x5c3280 | `compe_id`, `match_id`, `from_pid`, `room_id`, all numbers, at the root. A missing key fails the parse and, if the command's state is 5, resets it to 2 |
| `CMD_WATCH_COMMU_MATCH_WAITING` (push) | 0x550920 arms it | parser 0x5509a0 | `player_num` (must be below 3, otherwise the client sets an error state), `player_list` of `player_num` player records. Any `result` other than `NOERR` is `ERR_COMMUMATCHCANCELED` |
| `CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST` (reply and push) | 0x5504c0 | parser 0x550530, element reader 0x5c6910 | `match_list_num` (below 0x27), `match_list` |

Mailbox ids used with `FUN_005c4080`: 0x1a playable list, 0x1b apply, 0x1c reply, 0x1d cancel,
0x1e waiting, 0x1f watch (READ from the call sites 0x550a..0x556e..).

A bare `{"msg":"CMD_REPLY_COMMU_MATCH","result":"NOERR"}` and a bare
`{"msg":"CMD_APPLY_COMMU_MATCH","result":"NOERR"}` therefore parse cleanly. Neither reply was
the problem.

### Playable-match element (0x5c6910, stride 0x12c bytes)

Slot table read by `FUN_00d3a680` (0xd3a680): an entry is {name, type, destination, size}; a key
that is absent makes the reader return 0 and the whole list fails (the missing-key path is the
branch at 0xd3a7ac). Types used: 4 and 5 are 32-bit numbers, 9 is a string.

| key | type | stored at | note |
|---|---|---|---|
| `match_id` | 5, number | element +0 | the lookup key |
| `room_id` | 5, number | element +4 | |
| `apply_receive` | 9, string | element +8 as a byte | converted with `FUN_011108d0` against enum table 2, which is `FALSE`, `TRUE` (READ from the table at 0x1524bf0/0x16c21f8); the byte is 1 only for `TRUE` |
| `home_team_info` | nested record | element +0x0c | read by `FUN_005c60a0` |
| `away_team_info` | nested record | element +0x9c | same reader |

Team record (0x5c60a0): `cell_id`, `team_id`, `entry_user_count` (numbers), then
`entry_user_info`, a list of `entry_user_count` player records (reader 0x5c4270). Player record
keys: `pid`, `name`, `manner`, `is_restricted`, `division`, `rating`, `status`, `lang`, `index`,
`npid` (the existing `player_record` in `pes2011_commu_league.rs` matches).

The parser also counts the elements whose `apply_receive` is `TRUE` into +0x21440.

## 2. Where "Match has been Cancelled." comes from

The string is not in the executable image (searched as ASCII and UTF-16); it is a text resource
looked up by id. The id is READ at the only dialog call in B's invitation scene: 0x68d6e7,
`FUN_005227a0(scene, 1, 0x2000023)`, in the scene's state 4/0xb handler (`FUN_0068d530`, 0x68d530),
guarded by the byte at scene+0x189 (cancel flag) and shown once (scene+0x18a). Mapping id
0x2000023 to the English text is INFERRED (the id is the only cancel-flag dialog in the scene,
and the other cancel texts, "Match Cancelled." and "Matchmaking failed.", would come from the
error-name path `FUN_005227e0` when the flag is clear).

The scene's states are the byte at scene+0x139, its sub-state the byte at +0x13a (READ):

1. Accept pressed (`FUN_0068d150`, button 3 with the dialog result 1): sends the reply
   (0x5507d0) and moves to state 3, sub-state 3.
2. State 3 polls (`FUN_0068cd80`, case sub-state 3, 0x54bd80): when the reply arrives, +0x241e0
   is set to "NOERR" and the scene continues in `FUN_0068d380` case 2.
3. `FUN_0068d380` case 2 (sub-state 3), when the player accepted, calls `FUN_0068d030`
   (0x68d030), which does the checks in section 3. If it returns 0 the scene goes to state 0xb.
4. On success it sets state 6. State 6 (`FUN_0068d530` case 6, 0x68d530) runs every frame:
   - `FUN_00556cc0` (0x556cc0) polls the waiting-list mailbox; when a waiting push has been
     parsed it calls `FUN_0068cf10` (0x68cf10), which rebuilds the player panel and sets the
     cancel flag (+0x189) when the copied match's first byte (the accept-time
     `apply_receive`) is 0.
   - `FUN_00556ba0` (0x556ba0) polls the playable-list mailbox (0x213b4). When a new list has
     been parsed it returns 1, and then: if `FUN_0054bcc0` (0x54bcc0, linear search of the list
     by `match_id`) finds no element, or the element's byte at +8 (`apply_receive`) is 0, the
     scene sets +0x13a=0, +0x139=0xb and +0x189=1. State 0xb then shows message 0x2000023 and,
     because the scene holds the room, the lobby leaves it (`CMD_LEAVE_ROOM`).

The 233 ms gap fits step 4: the push of the playable list is the event that gets parsed, and
the cancel runs in the next scene update.

## 3. What the client checks at the moment of accept (`FUN_0068d030`, 0x68d030)

All of these must hold or the scene goes to state 0xb:

1. The match record held by the scene is built from the playable list
   (`FUN_0054bcc0(match_id)` then `FUN_005ddce0`, 0x5ddce0). The match must be in the list the
   client holds right now and its `apply_receive` must be `TRUE`; otherwise +0x189 is set
   (cancel dialog).
2. `FUN_005de060` (0x5de060): the `from_pid` of the `CMD_WATCH_COMMU_MATCH` push must be a `pid`
   in the `entry_user_info` of the match's `home_team_info` or `away_team_info`
   (`FUN_005dc8c0` / `FUN_005dc790`). If not it returns 0 and the scene goes to state 0xb
   without the cancel flag, so a different dialog (the error-name path) is expected.
3. The player panel is built from the `CMD_WATCH_COMMU_MATCH_WAITING` list
   (`player_num` below 3, `player_list` records); `FUN_005dca90` (0x5dca90) matches each
   player's `pid` against the two teams. The waiting list must have arrived before the accept
   (`FUN_0068d380` case 0 requests it) and be non-empty for the scene to leave state 5.

## 4. What the server must send, with types

- `CMD_REPLY_COMMU_MATCH` reply: `result` `NOERR` (string). Nothing else is read. Error values
  for this command in the client's table (0x1436800 region): `ERR_COMMUNOTEXIST`,
  `ERR_COMMUCOMPENOTEXIST`, `ERR_MATCHNOTEXIST`, `ERR_COMMUMATCHCANCELED` (READ names).
- `CMD_APPLY_COMMU_MATCH` reply to A: `result` `NOERR`. A's scene (`FUN_0068beb0` case sub-state
  2, 0x68beb0) goes to state 6 after it. A non-`NOERR` result is recorded as an error for the
  command and sends A to state 0xb with the error dialog. Error names for apply:
  `ERR_COMMUNOTEXIST`, `ERR_COMMUCOMPENOTEXIST`, `ERR_MATCHNOTEXIST`, `ERR_TARGETINGAME`,
  `ERR_PLAYERNOTINCOMPE`, `ERR_BUSY`, `ERR_COMMUMATCHREFUSED`, `ERR_DATABASE` (table at 0x1434e00).
- After the accept, every `CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST` the server sends B (reply or
  push) must still contain the accepted fixture: `match_id` 102 (number), `room_id` of A's room
  (number), `apply_receive` the string `TRUE`, and `home_team_info`/`away_team_info` with
  `cell_id`, `team_id`, `entry_user_count` and `entry_user_info` records that include both
  A's and B's `pid`. `match_list_num` must be below 39 (0x27).
- `CMD_WATCH_COMMU_MATCH_WAITING` pushes keep `player_num` at most 2 and `player_list` with the
  same records (challenger first is the server's current choice; the client does not require an
  order, it matches by `pid`).

## 5. What is not established

- Whether the observed push lacked match 102 or had `apply_receive` `FALSE`: the push bytes
  were not compared against this rule. Run `pes2011_commu_challenge.rs::playable` with the
  challenge already settled: it sets `apply_receive` from an open view, and a settled challenge
  has no open view.
- What ends state 6 on the success path. The scene has no exit other than the cancel flag in
  the code read; leaving it is by the room flow (B has already joined A's room), so the
  playable list must simply keep the fixture until the room match starts.
- The English text for 0x2000023 (INFERRED above).

# Addendum: what ends the challenger's wait (A's side)

Read from the client; same status words as above. OBSERVED run that prompted it: A sent
`CMD_APPLY_COMMU_MATCH`, B accepted, A got a bare `NOERR` for the apply, and exactly 60 s after
the apply A sent `CMD_CANCEL_COMMU_MATCH` and `CMD_LEAVE_ROOM` and showed "Matchmaking failed.".

## A's scene

Challenger scene update function: 0x68c640 area (state switch via the jump table at 0x68c880),
state byte at scene+0x139, sub-state at +0x13a (READ). States: 1 send (`FUN_0068bd80`, 0x68bd80),
3 wait for a reply (poll `FUN_0068c560`, 0x68c560, then dispatch `FUN_0068beb0`, 0x68beb0), 4 and
0xb error exit, 5 idle, 6 waiting for the opponent, 7 and 8 finished (return codes 3 and 2).
Sub-states of state 3: 1 ranking request, 2 apply, 3 cancel, 4 waiting-list arm.

1. Before the confirm dialog A sends `CMD_GET_COMMU_COMPERANKING` and then arms
   `CMD_WATCH_COMMU_MATCH_WAITING` (0x68beb0 case 0, via 0x556ca0). The arm reply is parsed by
   0x5509a0 like any waiting push: `result` `NOERR`, `player_num` (number, must be below 3),
   `player_list`. It lands in the same mailbox (+0x24270) as later pushes.
2. Yes on the confirm dialog (`FUN_0068c2e0`, 0x68c2e0) runs `FUN_0068c200` (0x68c200), which
   builds the waiting dialog and stores the start time (`timeGetSystemTime`, FUN_01150850) at
   scene+0x1a0, then sends the apply (state 3, sub-state 2).
3. 60 s timer: state 6 (0x68c6df) and the apply poll (`FUN_0068c140`, 0x68c140) both compare
   now minus +0x1a0 with 0xea60 (60000 ms; the poll uses less than 0xea61). On expiry the scene
   zeroes +0x1a0, sets the timed-out byte +0x1a4 to 1 and sets the dialog's close flag
   (0x949c50, dialog +0x145). The dialog then closes with result 2 and, with +0x1a4 set, the
   scene shows the failure; the cancel A sent is the client's reaction to that (0x68c2e0 and
   0x68c3d0 button handlers). This matches the 60 s in the log.
4. The apply reply IS polled while the timer runs. `FUN_0068c560` case sub-state 2 calls 0x68c140
   (still waiting: returns 1), then reads the apply mailbox 0x240cc through `FUN_005c4080` and
   returns 1 once a reply is there. Only `result` is read (0x54bd00 stores 1 for NOERR, 2
   otherwise at +0x24154). Dispatch case 1 of 0x68beb0 then moves A to state 6. So the NOERR
   moves A from the apply wait to state 6, and no further key is needed in the apply reply.
   Any other `result` is recorded as an error and sends A to state 0xb; `ERR_PLAYERNOTINCOMPE`
   (literal at 0x1466018) gets its own dialog id 0x2010017, other names go through 0x5227e0.

## What ends state 6 successfully

State 6 has no exit of its own except the timeout. Each frame it polls the waiting mailbox
(`FUN_00556cc0`, 0x556cc0, parser 0x5509a0) and, when a waiting message parsed, runs
`FUN_0068c030` (0x68c030). That function copies the `player_num` players, classifies each by
`pid` against the match's two teams (`FUN_005dc8c0`, `FUN_005dd130`), flags the one equal to
the local profile id, and hands the count and list to the dialog (`FUN_00949c10`: present =
`player_num`, list = the records). The dialog (`FUN_0094a640`, 0x94a640) then compares:

- present = the `player_num` of the latest waiting message (+0x1d8);
- expected = 1 (self) + the other members of A's own team + all members of the other team,
  counted from the match record's `entry_user_info` lists (`FUN_0094a880`, 0x94a880, stored at
  +0x1d4). For one user per cell expected is 2.

When present equals expected the dialog calls `FUN_00949d20(1)` (0x949d20): it switches to the
"ready" layout and starts a 5000 ms countdown (+0x148, +0x14c, +0x150). The dialog update
(0x94a260 area) ends that countdown, or an A-button press, with dialog result 3 (`FUN_00750030`
with 3). The scene's dialog handler (`FUN_0068c3d0`, 0x68c3d0) maps result 3 to
`FUN_006b9550` (0x6b9550), which sends `CMD_GET_COMMU_TEAM` with `cell_id` (a number, taken
from a team slot of the dialog) and moves the scene on, the same route B's scene takes
(`FUN_0068d280`, 0x68d280). Result 4 from the dialog sends `CMD_CANCEL_COMMU_MATCH`.

So the wait ends on a `CMD_WATCH_COMMU_MATCH_WAITING` message to A with:

| key | type | value |
|---|---|---|
| `result` | string | `NOERR` (anything else is `ERR_COMMUMATCHCANCELED` and closes the dialog) |
| `player_num` | number | equal to expected (2 for one user per cell; the parser rejects 3 or more) |
| `player_list` | list of `player_num` player records | `pid` of A and of B, plus `name`, `manner`, `is_restricted`, `division`, `rating`, `status`, `lang`, `index`, `npid` |

`pid` values must be the `pid`s present in the `entry_user_info` of the playable match's home and
away `*_team_info`: the dialog slot matching (`FUN_0094a500`, 0x94a500, compares record +0x74 with
the slot's +0x6c) ignores a player it cannot place. Nothing in the code read ties readiness to the
room player list, a game phase or an enum value; only the waiting message counts.

## Diagnosis of the observed run

INFERRED, no capture of A's mailbox: the server sent the `WAITING` message only to B (at the
apply) and, on accept, only bare `NOERR` replies and playable lists. A therefore never received a
waiting message with `player_num` equal to expected, never reached the ready state, and the 60 s
timer ended the scene. The fix is to push A (and B, whose scene uses the same dialog) a
`CMD_WATCH_COMMU_MATCH_WAITING` with `player_num` 2 and both player records when B accepts, and
to answer A's own arm of that command with `NOERR` (check that the log shows A sending it before
the apply: 0x68beb0 case 0 sends it ahead of the confirm dialog).

## Still open

- What the scene does after `CMD_GET_COMMU_TEAM` returns (states 2/7/8 and the return codes 2 and
  3 handed to the caller) was not followed to the room-start code.
- Whether the 5 s countdown or a button press fires in practice was not observed.
