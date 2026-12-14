# PES 2020 myClub entry: why the client leaves after the dialog

Observed 2026-10-21 against this server with a created club (18 cards, one
manager, squad 1 as main and cloud squad): entering myClub shows "The
following squads have been updated using the latest available data:" with an
empty list, the hint about Squad Management, then OK, and the client sends
`CMD_LEAVE_ONLINE_MODE`. The thirteen requests before it all got `NOERR`.

Tags: READ means taken from the decompiled client (dump
`pes2020.dump`, Ghidra project `p20`, image base `0x140000000`). INFERRED
means concluded from READ facts with one link not seen. OBSERVED is traffic.

## The node

The entry sequence is one scene-flow node, `FUN_1413b5f90` (READ; function
`0x1413b5f90-0x1413b781c`), called every frame with the node in `this`, its
state in `this+0x90` and an out flag in `param_2`. It is the PES 2020 twin of
PES 2021's `0x1413de360` (the same dialog text id `0x22602d3`, the same
`OnlineMyClubGetMyTeamData` shape). It starts child tasks by class name with
`FUN_140fe8c90` and reads each one's outcome with `0x1413630f0` (0 running,
1 done, -1 failed). Switch table at `0x1413b77bc` (READ).

| State | What it does (READ) |
|---|---|
| 0, 1 | Not in the tutorial: go to 6. Tutorial step 4: go to 2 |
| 2 | `CmdSendMyclubProgressStatus` (tutorial only) |
| 4 | `CmdGetMyclubUserInfo` |
| 6 | `CmdGetMyclubGameplayerlist` and `CmdGetMyclubCoachlist` |
| 8 | `CmdGetMyclubSquadlist` |
| 9 | Squad container (`data+0x5b8`) empty: go to 0xd. Else 10 (11 in the tutorial) |
| 10 | Seven children: `SquadGameplan`, `SetMyclubMainSquad`, `SetMyclubCloudSquad`, `GetMyclubItemlist`, `PlayerNumberFixation`, `Scoutlist`, `WeeklyRankingBasicInfo` |
| 0xb | Waits for all seven. Any result other than 1: state 0x15. All 1: dialog (below) and state 0xc, or state 0x17 when the dialog is not due |
| 0xc | No code in the switch (jump table entry is the default, returns false) |
| 0xd to 0x14 | No squad on the club: set the first manager, local saves, fetch the squad list again, then back to 8 |
| 0x15, 0x16 | Error and plain exit: fires the transition name `return` (`UNK_1428dee50`) through `FUN_1412eba60` and sets `*param_2 = 0` |
| 0x17 | Normal exit, below |

## (1) The "squads have been updated" dialog

READ, state 0xb at `0x1413b6d6a-0x1413b6e2b`. The dialog is built with
`FUN_140e51200` and text id `0x22602d3`, formatted with a string made from up
to eight names. The names come from eight byte flags at
`(func_0x141492ab0()+0x50) + 0x40446 + i` and are looked up with
`0x1414975e0`; a flag that is zero adds nothing. The dialog is created
whether or not any flag is set, so an empty list is the normal case for a
client with no flagged squad data. It is shown only when the per-session byte
at `func_0x141eec7f0(...)+0xd0` is 0 and `0x141012170(0)` says the player is
not in the tutorial; it then sets that byte, so it appears once per session.

It does not depend on our squads or cards. The 2021 note already says the
same of its twin. The hint about Squad Management is most likely the tail of
the same text id (INFERRED; the text archive was not read). Nothing to fix.

## (2) What leaves the node

Order of events, READ unless marked:

1. State 0xb passes only if the outcomes of all seven children are 1
   (`0x1413b6b4b-0x1413b6d9e`). The dialog appeared, so all seven passed;
   no reply was refused. This rules out every reply after
   `WEEKLY_RANKING_BASIC_INFO`, including its empty `basic_info`.
2. After the dialog the node sits in state 0xc. A handler at `0x14d4309b0`
   (READ) does: if the event's type (`[rdx+8]`) is `0x1080005` and the node's
   `+0x90` is `0xc`, set `+0x90 = 0x17`. That the event is the dialog close
   and that the handler belongs to this node are INFERRED: 0xc to 0x17 is the
   only such pair, and no other write to `+0x90` leaves 0xc (a scan for
   `mov [reg+0x90], imm` found none for 0xc in this class).
3. State 0x17 (READ, `0x1413b76da`): let `p = *(int*)(user_info + 8)`, where
   `user_info = *(mgr_data + 8)` (`0x1413f7370`). If `p != 0`: fire
   `newmode` when `p == 1`, otherwise `continue`, and set `*param_2 = 1`.
   If `p == 0`: state 0x15, which fires `return` and leaves. That is the
   observed exit, straight after the dialog's OK.
4. `p` is the myClub progress step, the index into the `PROGRESS_*` table
   (`0x142a7bd30-0x142a7bdc0` strings, pointer slots `0x143780560-0x143780588`,
   READ): 0 `PROGRESS_CREATE_TEAM`, 1 `MEMBER_CHANGE`, 2
   `CONTRACT_SPECIAL_AGENT`, 3 `SCOUT_SETTING`, 4 `INFO_MYCLUB`, 5
   `CONTINUE_MYCLUB`. Evidence it is that index: `0x141012170` returns true
   for `p` in 1..4 (the tutorial steps) and state 0/1 sends
   `CmdSendMyclubProgressStatus` when `p == 4` (READ, same as the 2021 note).
5. `CMD_GET_MYCLUB_USER_INFO` decodes `progress_status` as text into the
   reply struct at `+0xc0` and only when the key is present
   (`FUN_141d7af40`, READ, around `0x141d7b550`). The conversion from that
   text to `p` is in obfuscated code (the table is referenced from
   `0x14a9660b4`, inside the relocated region) and was not read. INFERRED:
   a missing key leaves `p` at 0, and a `PROGRESS_CREATE_TEAM` also gives 0.

Our reply (OBSERVED in `pes-gate`, rqid 148) for a created club carries
`gp`, `pes_point`, `team_name*`, `base_team_id`, `home_town` and no
`progress_status`. `answer_read` in
`crates/pes-era-keyvalue/src/pes2021_myclub.rs` sets it only for a player
without a club; the club branch that sets it is in the economy handler, which
PES 2020 does not use. So `p` is 0, the dialog passes, then state 0x17 exits.

## Minimal change

In `CMD_GET_MYCLUB_USER_INFO` for a player who has a club, on titles that run
without the economy (PES 2020, and check PES 2019 and 2017), add
`progress_status` = `PROGRESS_CONTINUE_MYCLUB` (index 5,
`pes2021_myclub_catalogue::PROGRESS[5]`). That makes state 0x17 fire
`continue` and the club house load. Values 1..4 would start the tutorial
branch, and 0 is what leaves.

Confirmed (OBSERVED, `docs/coverage.md`): after the `PROGRESS_CONTINUE_MYCLUB`
reply the client reaches its Club House.

Open: why PES 2019 did not leave with the same reply was not examined; its
entry node may end differently, or its reply may have carried a value. Not
checked.
