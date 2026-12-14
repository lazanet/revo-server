<!-- Read statically from a dump of the running PES 2013 client, 2026-09-26. Addresses are the client's; scratch decompile names are not kept. -->
# PES 2013 in-match commands, read from the client

Source: `pes13-online.bin` (base 0x400000), static only. OBSERVED = read from code at the named
address. INFERRED = one link not read, or a meaning/name attached to an observed value.
Decompiles: scratchpad `m6460f0.c` (from su1.c), `im1.c`..`im7.c`; disassembly `d6460f0.asm`,
`d5c4080.asm`, `d644.asm`.

## 0. Serialisation helpers (OBSERVED)

Request field writers on a request object (`this+0x6c` buffer), a comma is inserted when the
buffer is non-empty:

| helper | output | used for |
|---|---|---|
| 0x589760(key, std::string*, 1) -> 0x587a00 | `key="value"` (escaped by 0x5876d0) | enum strings |
| 0x5897a0(key, v) -> 0x587d40 -> ostream 0x458990 (num_put slot 0x18) | `key=123` | pid, gameplayer ids |
| 0x589780(key, v) -> 0x587c10 -> ostream 0x4636e0 (num_put slot 0x1c) | `key=123` | team ids, counts |
| 0x589800(key, std::string) -> 0x5880f0 | `key=<raw>` (no quotes) | lists |
| 0x589840(std::string) -> 0x404140 | raw append | `,injury_data={...}` |
| 0x5896f0(name) | names the command and sends it (0x5af9e0) | |

`0x58f060` is **not a reply consumer**: it cancels/resets a request handle before it is reused
(0x58f060 body: `param_1[0xf..0x11] = -1`, vtbl[0]). reply-fields.txt's "consumer 0x58f060" for
SET_FORFEITEDGAMEEND / REQ_FORFEITEDGAME_REPLY is a mis-pairing.

Enum tables (count 0x1501a58[t], strings 0x16908f8[t]; 0x10f9780 index->string,
0x10f96e0/0x10f97b0 string->index, -1 if unknown):

| t | values |
|---|---|
| 0x00 | SYNC_FAILED, DEGRADE, UNKNOWN |
| 0x03 | YELLOW, RED, NONE |
| 0x21 | NORMAL_END, DISCONN_FORFEITED, OWNGOAL, NORMAL_FORFEITED, NOGAME, GIVEUP |
| 0x22 | HOME, AWAY |
| 0x23 | ENTRY, 1ST, BREAK1, 2ND, BREAK2, EX1ST, BREAK3, EX2ND, BREAK4, PK, END |
| 0x51 | GK, SW, CB, LSB, RSB, DMF, CMF, LMF, RMF, OMF, LWG, RWG, ST, CF |
| 0x61 | BEGINNER, AMATEUR, STANDARD, PROFESSIONAL, TOPPLAYER, SUPERSTAR |
| 0x63 | WINNER_NONE, WINNER_HOME, WINNER_AWAY |
| 0x64 | NO, YES |

## 1. The in-game machine 0x6460f0 (OBSERVED)

Member of the match container (scene 0x84): ctor 0x6454d0 called from container ctor 0x5f744f,
vtable 0x1432908 (slot 4 = 0x6460f0), reset 0x645790 from 0x5f6d47. Runs on **both** clients.
`+0x64a` = `[0x19e8648]+0x48f8 == 1` (own Multiplayer slot is 1 = host).

- Every tick, while `0x16ef019 == 0`: 0x645a80 polls the GAMEADDPOINT handle (sec. 4).
- State 0 registers WATCH handles and goes to 1:
  `+0xf8` CMD_WATCH_GAMEADDPOINT (0x645f20, sets 0x16ef019=0), `+0x318` CMD_WATCH_ABNORMALEND,
  `+0x3a0` CMD_WATCH_GIVEUP, `+0x180` CMD_WATCH_FORFEITEDGAMEEND, `+0x208` CMD_WATCH_INJURYGAMEEND,
  `+0x290` CMD_WATCH_OWNGOALGAMEEND. So all six are registered at container entry, before
  SET_GAMEMEMBERENV.
- State 1: tracks room state (`[0x16e9fa8]+0x1fc` into `+0x64c`, serial +0x200); a change from
  4 (RESULT) to 2 (SETENV) resets all end flags (0x6453e0) and clears `+0x649`. Polls the five
  watches (sec. 5), then pops one queued event (0x6453a0; queue 50 x 0x190 at 0x16ea1f0, push
  0x645340(type) returns the slot). If `+0x649` is set and the queue is empty -> state 0x1869e.
- After sending an event on handle `+0x538`, state 2: **reply `result != "NOERR"` -> state 3**:
  sends `CMD_SEND_ABNORMALEND reason="UNKNOWN"` on handle +0x5c0 (0x647ab7), state 4 waits for any
  reply, then 0x1869e. `result == NOERR` -> state 1. No other reply field is read for any event.
- State 5 (after REQ_FORFEITEDGAME_REPLY on +0x428): NOERR -> 1, else 0x1869e.
- State 0x1869e: done if the GAMEADDPOINT handle has received anything; otherwise after 10000 ms
  sets the abnormal flag `+0x660` (-> abandon dialog, sec. 6).

### Event -> command (poster, guard, fields)

| ev | command | poster (call sites) | sent by | fields, in wire order |
|---|---|---|---|---|
| 0 | CMD_CHANGE_GAMEPHASE | 0x10d5d60 (start: idx 0..4 -> 1ST,2ND,EX1ST,EX2ND,PK), 0x10d5cf0 (break: idx 0..3 -> BREAK1..BREAK4), 0x10d5a00 (END) | host (`+0x64a`, and poster checks slot==1) | `phase` text, table 0x23 |
| 1 | CMD_SET_INJURYGAMEEND | 0x10d5900 (0xc761c8, 0xb4a1a0) | host | `side` text HOME/AWAY |
| 2 | CMD_ADD_SCORE | 0x10d5b50 (0xc76159, 0xc761a7) | host | goal_side, goal_gameplayer_id, goal_player_side, assist_side, assist_gameplayer_id, assist_player_side, goal_player_pid |
| 3 | CMD_ADD_FOUL | 0x10d5a30 (0xc76059) | host | card_pid, card_side, card_gameplayer_id, card_kind, injury_side, injury_gameplayer_id, injury_data={...}, injury_all, injury_one |
| 4 | CMD_SET_GAMETEAM | 0x10d5970 (0xb47fd9) | host | home_team_id, away_team_id (int) |
| 5 | (none) | 0x10d5960 (0xb4a93d, 0xb4a995) | - | sets state 1, `+0x649=1` |
| 6 | CMD_LEAVE_GAME | 0x10d5950 | any, only if `0x534c20()` false (`[0x16e98c8]+0x58` not in 3..10) | `pid` = own (0x54d010) |
| 7 | CMD_SEND_ABNORMALEND | 0x10d5940 | any | `reason="UNKNOWN"` |
| 8 | CMD_SET_FORFEITEDGAMEEND | 0x10d58b0 | any, only if GAMEADDPOINT not yet received | none |
| 9 | CMD_SEND_ABNORMALEND | 0x10d58d0(a,b), 0xc76a1d | a==1: host only and grace counter `[0x19e7dc8]==0`; else any | `reason`: a!=0 SYNC_FAILED, b!=0 DEGRADE, else UNKNOWN |
| 10 | CMD_SET_GAMEMEMBERENV | 0x10d59a0 | host, and room state != 3 (GAME) | envlist (0x5c51b0) |
| 11 | CMD_SET_GAMEMEMBER | 0x10d59b0 (0xb47dad, 0xb49cfd, 0xb4a97d) | host, room state != 3 | none |
| 12 | CMD_SET_COMMU_MATCHINFO | 0xc51d37 | community modes only | possession_average_h, shot_h, suffer_shot_h, _a x3 |
| 13 | CMD_SEND_ML_GAMEPLAYERS | 0x10d6350 | ML only (`[0x16ea008]`) | pid, gameplayer_id_list_num, gameplayer_id_list=[..] |
| 14 | CMD_SET_ML_MYTEAM_PLAYER_RATING | 0x10d62d0 | ML only | pid, rating_num, rating_list |
| 15 | CMD_SET_GAMEPLAYER_PLAYTIME | 0x10d60f0 (0xc4dc76, 0xc524dc) | **any** | sec. 3 |
| 16 | CMD_SEND_NICE | 0x10d5840 | any | pid |
| 17 | CMD_SEND_NICE_TEAMRANK | 0x10d5820 | any | to_pid, pid |
| 18 | CMD_SET_TEAMRANK_EVALUATION | 0x10d5800 | any | pid, evaluation (float*K rounded) |
| 19 | CMD_SEND_GIVEUP | 0x10d58c0, 0xc4d813 | any; sets `+0x663` (self gave up) | `pid` = own |

"Room state" is the value last pushed in CMD_WATCH_ROOMSTATE `state`: pushing GAME before events
10/11 are processed makes the host drop them silently.

## 2. Triggers (engine event dispatcher 0xc75f80, switch on ev+0x10; OBSERVED code, INFERRED names)

| engine ev | action |
|---|---|
| 3 (foul) | ADD_FOUL. card_kind: ev+0x22 -> YELLOW, ev+0x23 -> YELLOW, ev+0x24 -> RED, none -> NONE (card_gameplayer_id then 0). card_side = ev+0x1c; card_pid = pid of Multiplayer slot ev+0x3c+1 (0 if 0xff/no slot). injury_side = !card_side; injury_gameplayer_id = ev+0x4c if 0x1175c20 true else 0; injury_data bytes ev+0x40/41/42, level_no_self_conscious always 0; injury_all = 0x1175970(data) u16; injury_one = 5 |
| 7 (own goal) | ADD_SCORE goal_side = !ev+0x1c, goal_player_side = ev+0x1c, assist_* = side values, assist_gameplayer_id 0 |
| 8 (goal) | ADD_SCORE goal_side = goal_player_side = assist sides = ev+0x1c, goal_gameplayer_id ev+0x38, assist_gameplayer_id ev+0x3c |
| 34 (PK kick scored, ev+0x1d, ev+0x1c<32) | ADD_SCORE all sides = ev+0x18, gameplayer ev+0x28, no assist |
| 15 (period start) | phase 1ST/2ND/EX1ST/EX2ND/PK by ev+0x18 |
| 33 | phase PK if ev+0x18 |
| 10 (period end) | ev+0x2c set -> END; else BREAK1..4 |
| 11; 32 with ev+0x18==4 | END |
| 12 | SET_INJURYGAMEEND side = AWAY if ev+0x30 < ev+0x34 else HOME |

Also 0xb49f00 (mode 0x0d, a side left with < 2 slots): SET_INJURYGAMEEND side = the other side.
0xb49f00 runs on every tick of the match object (`0xb4af3b`) and checks the sides only when the
count of active Multiplayer slots (`[+0x150]+0x4a50`, eight slots of `0x398`) differs from the last
tick's (`+0x186`). Event 12 is a separate path: traced on an Inter Community Match with one console a
side (2026-10-07), it carried `ev+0x30` 3 and `ev+0x34` 0 (an awarded 3-0, INFERRED) and ended the match early
(after 51 s, 125 s, 0.5 s after a goal, 0.5 s after END), while 0xb49f00's check never ran.
So `side` = the side that still has players (INFERRED: the winner). Normal match sends
1ST, BREAK1, 2ND, END; with extra time BREAK2, EX1ST, BREAK3, EX2ND, then BREAK4, PK, END.
ENTRY only as an out-of-range fallback.

ADD_SCORE side values: 0 -> HOME, nonzero -> AWAY. goal_player_pid is the pid of the slot
(0 if the scorer is not a human slot). `*_gameplayer_id` are passed through 0x1178160 whose
result is discarded (value sent unchanged).

## 3. CMD_SET_GAMEPLAYER_PLAYTIME wire form (OBSERVED 0x64748c..0x647a4a)

    player_list_num=N,player_list=[{gameplayer_id=I,play_time=T,position=GK},...],
    opponent_player_list_num=M,opponent_player_list=[{...},...]

List values and `position` are **unquoted**; play_time <= 90 (clamped 0x5a); lists <= 32.
Posted after the match by 0xc51890 (match-end method of the match scene, vtable 0x15441f4) and by
0xc4d4a0 when the player quits via the pause menu (after SEND_GIVEUP). No pid field.

## 4. CMD_WATCH_GAMEADDPOINT (the result push) - parser 0x5c4080 (OBSERVED)

Handle +0xf8, polled by 0x645a80. `result` must be NOERR, else abnormal flag `+0x660` (abandon).
On NOERR: parse into `[0x16e98dc]`, set 0x16ef019=1 (received), then switch on gameend_reason.
Parse requires `[0x16e98dc] != 0` and `0x1194980() != 0`.

| key | reader | type | stored |
|---|---|---|---|
| winner_side | 0xce5b10 | text, table 0x63 | +0x55c (0/1/2) |
| gameend_reason | 0xce5b10 | text, table 0x21 | +0x560 |
| player_count | 0xce5700 | int32; <= 0 ends the parse | |
| player_list[i].pid | 0xce5660 | uint32; missing ends the loop | rec(i<8)+4; mapped to a Multiplayer slot (bit31 set) and side (bit30) |
| .team_id | 0xce5660 | uint32 | +0x50 |
| .skill_level | 0xce5b10 | text, table 0x61 | +0x48 |
| .nickname_id | 0xce5660 | uint32 | +0x4c |
| .addpoint / .point / .oldrating / .rating / .vs_count | 0xce5700 | int32 | +8 / +0xc / +0x10 / +0x14 / +0x18 |
| .trophy.sccessive5 / .trophy.high_success / .trophy.final_advancement / .trophy.competition_victory | 0xce5b10 | text NO/YES | |
| .rating_compe | 0xce5700 | int32 | +0x1c |
| .get_spike_id[j], .get_ball_id[j], j=0..4 | 0xce5700 | int32 | |

`player_list[i].x` and `get_spike_id[j]` are getter paths: send `player_list=[{pid=..,..},..]`
and `get_spike_id=[a,b,c,d,e]`.

gameend_reason -> flag (0x645a80): NORMAL_END none; DISCONN_FORFEITED `+0x670`; OWNGOAL `+0x680`;
NORMAL_FORFEITED `+0x678` (the injury flag); NOGAME `+0x660` (+ `+0x662`/`+0x661` from the last
ABNORMALEND reason SYNC_FAILED/DEGRADE); GIVEUP `+0x664`; unknown/unparsed -> `+0x660`.

Waiters: post-match scene 0x5ff660 state 0x1d waits **up to 4000 ms** for it, then shows the
points screen (0x10b6f50) or skips to state 0x20; state 4 uses winner_side for local W/D/L
(mode 0xd, skipped if NOGAME); state 0xb compares the winner's pid/team_id for the
completed-win-team feature. In-match method 0xc506d0 (msg 0x116) also shows it.

## 5. Other WATCH pushes (handlers in 0x6460f0 state 1; OBSERVED)

All require `result="NOERR"`; a non-NOERR push is consumed and ignored.

| push | fields read | client action |
|---|---|---|
| CMD_WATCH_ABNORMALEND | `reason` text table 0 -> +0x658 (default UNKNOWN) (0x645c40) | serial +0x65c, `+0x649=1` (stop events). Dialog only once `+0x660` is set (GAMEADDPOINT NOGAME, or 10 s without GAMEADDPOINT) |
| CMD_WATCH_FORFEITEDGAMEEND | none | ignored while `[0x19e7dc8] > 0`; else `+0x670`, sends **CMD_REQ_FORFEITEDGAME_REPLY** (no fields, handle +0x428, state 5) |
| CMD_WATCH_INJURYGAMEEND | `win_side` text HOME/AWAY -> `[0x16e98dc]+0x55c` = 1/2 (else 0) (0x645f60) | `+0x678`; `+0x649` if 0x534c20() |
| CMD_WATCH_OWNGOALGAMEEND | none | `+0x680`, `+0x649=1` |
| CMD_WATCH_GIVEUP | none | `+0x664`, `+0x649=1` |
| CMD_WATCH_SERVERMATCHEND | registered only at 0x5b7642 (competition league); not in a room match | |
| CMD_WATCH_ROOMSTATE | event/owner_pid/state (docs/pes2013-match-entry.md) | machine: state feeds `+0x64c` (see sec. 1) |

## 6. What the flags do: container 0x5f77f0 -> 0x5f7120(reason) (OBSERVED; text from dt05_e)

| flag | reason | dialog | follow-up event (kind) |
|---|---|---|---|
| +0x660 with +0x662 | 2 | 0x20f0057 "This match will be abandoned due to unforeseen circumstances." | LEAVE_GAME + ABNORMALEND UNKNOWN |
| +0x660 with +0x661 | 7 | 0x1fa0039 "...connection quality has significantly worsened." | ABNORMALEND DEGRADE |
| +0x660 otherwise | 0 | 0x20f0057 | ABNORMALEND UNKNOWN |
| +0x663 (self gave up) | 0xd | 0x1fa000d "Match Finished." | none |
| +0x664 (not self) | 0xe | 0x2030040 "Your opponent has abandoned the match. As a result, you have been awarded the win." | none |
| +0x670 | 1 | 0x1fa0030 "...communications with other users have been lost." | SET_FORFEITEDGAMEEND (if no GAMEADDPOINT yet) |
| +0x680 | 3 | 0x1fa0038 "This match will now be abandoned for improper conduct." | LEAVE_GAME |
| +0x678, mode `[0x16e98c4]==0xd` | 0xf / 0x10 | 0x1fe0012 "forfeited match. You WIN!" / 0x1fe0013 "... You LOSE!" | LEAVE_GAME |
| +0x678, modes 1,2,3,8,9,10 | - | 0x5b1920(1) | |

Injury WIN/LOSE test (0x5f7911): WIN if `win_side == own_side+1`; LOSE only if win_side < 2 and
not equal. A HOME player with win_side=AWAY (2) gets no dialog (client quirk, OBSERVED).

0x5f7120 also broadcasts 0x500005c, which makes the room send CMD_ENTRY_GAME entry=FALSE
(docs/pes2013-match-setup.md).

## 7. After the match: post-match manager 0x6446d0 (OBSERVED; order INFERRED)

Created by container handler 0x5f81a0 on 0x5000056 (arg = abandon kind or 0), vtable 0x1432280,
update 0x6449d0: state 1 unit 0x689a90 (idle unless state set externally: GET_GAMEADDPOINT when
room state==4, SET_COMMU_MATCHINFO), state 4 unit +0x330 (CMD_GET_PLAYERINFO, INFERRED from
0x5a8970 pairing), **state 5 CMD_GET_MATCHID** (0x644e70: no fields; 0x644b60 reads `match_id`
through 0xce6140 = path getter, unquotes, stores a **std::string**; any token accepted; only
result checked for NOERR first), copied to +0x7c and passed to 0x545cf0(`[0x16e9904]`). Runs on
every client.

## 8. Not in the match path

- CMD_SEND_ROOMP2PDATA / BYPID: names referenced only by the kinds table (0x15e0a90/98); never sent.
- CMD_SET_GAMESIDE (0x61bd20: room_id, side) is a room command; CMD_SET_GAMEPLAN (0x5d27c0:
  gameplan_data_size, gameplan_data, mode ML/ML_COMPE/COMPE) belongs to those modes.
- 0x62e600, 0x6a4120, 0x6a1350: room/lobby machines that also watch ABNORMALEND/FORFEITEDGAMEEND
  and send SET_FORFEITEDGAMEEND / REQ_FORFEITEDGAME_REPLY; not read.

## 9. Table

| command | dir | sender | fields (type) | server reply | server follow-up | grade |
|---|---|---|---|---|---|---|
| CHANGE_GAMEPHASE | C->S | host | phase (text 0x23) | result=NOERR | on END: GAMEADDPOINT to both | OBS / follow-up INF |
| ADD_SCORE | C->S | host | goal_side, goal_player_side, assist_side, assist_player_side (HOME/AWAY); goal_gameplayer_id, assist_gameplayer_id, goal_player_pid (int) | NOERR | none read; server tallies (own goal: goal_side != goal_player_side) | OBS / INF |
| ADD_FOUL | C->S | host | card_pid, card_gameplayer_id, injury_gameplayer_id, injury_all, injury_one (int); card_side, injury_side (HOME/AWAY); card_kind (YELLOW/RED/NONE); injury_data={part,symptom,level,level_no_self_conscious} (int) | NOERR | none | OBS |
| SET_GAMETEAM | C->S | host | home_team_id, away_team_id (int, u16; ML 0x1000/1 -> 1407) | NOERR | none | OBS |
| SET_GAMEMEMBERENV / SET_GAMEMEMBER | C->S | host | envlist / none | NOERR | none | OBS |
| SET_INJURYGAMEEND | C->S | host | side (HOME/AWAY, side with players) | NOERR | WATCH_INJURYGAMEEND win_side; GAMEADDPOINT NORMAL_FORFEITED | OBS / INF |
| SET_FORFEITEDGAMEEND | C->S | the client that lost its peer | none | NOERR | GAMEADDPOINT DISCONN_FORFEITED, winner = sender | OBS / INF |
| SEND_ABNORMALEND | C->S | any | reason (SYNC_FAILED/DEGRADE/UNKNOWN) | NOERR | peer: WATCH_ABNORMALEND; both: GAMEADDPOINT NOGAME | OBS / INF |
| SEND_GIVEUP | C->S | quitter | pid (int) | NOERR | opponent: WATCH_GIVEUP; both: GAMEADDPOINT GIVEUP | OBS / INF |
| LEAVE_GAME | C->S | any | pid | NOERR | | OBS |
| SET_GAMEPLAYER_PLAYTIME | C->S | both, at end | sec. 3 | NOERR | | OBS |
| REQ_FORFEITEDGAME_REPLY | C->S | receiver of WATCH_FORFEITEDGAMEEND | none | NOERR (else machine stops) | | OBS |
| GET_MATCHID | C->S | both, after match | none | NOERR, match_id (text) | | OBS |
| WATCH_GAMEADDPOINT | S->C | server | sec. 4 | - | - | OBS |
| WATCH_FORFEITEDGAMEEND | S->C | server, to survivor on peer loss | result | - | - | OBS / INF |
| WATCH_INJURYGAMEEND | S->C | server | result, win_side | - | - | OBS |
| WATCH_OWNGOALGAMEEND | S->C | server (own-goal abuse) | result | - | - | OBS / INF |
| WATCH_GIVEUP | S->C | server, to opponent | result | - | - | OBS |
| WATCH_ABNORMALEND | S->C | server | result, reason | - | - | OBS |

Every in-match reply must be `result="NOERR"`: any other value on an event makes the client send
`CMD_SEND_ABNORMALEND reason="UNKNOWN"`, stop sending events, and 10 s later show "abandoned due
to unforeseen circumstances" unless a GAMEADDPOINT arrived.
