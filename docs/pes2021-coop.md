# PES 2021 co-op, read from the client

What a server must do for PES 2021's online co-op (2v2 and 3v3), read out of
`PES2021.exe` (PE32+, image base `0x140000000`, the retail file on disk). Every
address is a virtual address in that file. **OBSERVED** means read from the
code. **INFERRED** means it follows from the code with one link not traced.
Nothing here has been seen on a wire: no capture of co-op exists, and no
client has been run against any of it.

The reply decoders, field by field with types and nesting, are in
`coop-decoders.txt`. This file covers what
the decoders cannot show: which task sends what, what it waits for, and what
the server owes. It builds on `docs/pes2021-matching-sequence.md`, whose
relay check, match session and result push co-op reuses unchanged.

## Shape of the mode

Two ways in, one path out (OBSERVED):

- **Quick co-op.** A player alone goes through *group matching* first: the
  server forms a group of up to three players and pushes it. A player with a
  local guest skips that step. The client builds the group itself from the
  player and the guests (`0x140d7f560` -> `0x14107e3d0`). Either way the group
  then goes through *co-op matching*: the server pairs two groups and pushes
  the pairing.
- **Co-op room.** Players gather in a room. The owner sends the room to
  matching, and the listed members go straight to co-op matching as one group
  (`0x1413a41c0`).

After the pairing both ways run `TaskCoopSession` and `TaskCoopStartGame`,
which are the quick-match session with more peers.

**A group holds at most three entries** (`0x141039780` and `0x14111529d` push
a member only while the size is below 3). A local guest is an entry of its own.
It carries **its host's `pid`** and a `guest_kind` of `GUEST` or
`PLATFORM_GUEST`, and it occupies a team slot. So two clients with two local
players each make a 2v2 as two groups of two, with no group matching (the code
path is OBSERVED; that it plays is INFERRED). Only non-guest pids take part in
the notice barrier and in the NTL mesh. `is_3member_coop` is a PES League
competition-regulation key, not a mode switch.

## The client's matching state (OBSERVED)

`ctx = *(0x140ff3ec0() + 0x30)`:

| field | meaning |
|-|-|
| `ctx+0x58` | own group: `+0` group_id, `+4` side (0 HOME, 1 AWAY), `+8` owner_pid, members at `+0x18` (0x68-byte entries: `+0x28` pid, `+0x30` is_guest, `+0x31` platform guest) |
| `ctx+0x90` | the opponent group, same layout |
| `ctx+0x88` | group-matching status |
| `ctx+0xc0` | co-op matching status |
| `ctx+0xf8` | the match host's pid |

## TaskCoopMatchingManager (vtable `0x142831428`, Action `0x14107d0f0`)

State at `+0xb8`. Entry `0x14107e380` (solo, no guest) starts at state 1.
Entry `0x14107e3d0` (guests, or from a room) starts at state 6, or 4 for vs
COM.

| state | runs | on success | on failure |
|-|-|-|-|
| 1-2 | `TaskCoopGroupMatching` | 6 | retry from 1 |
| 6-7 | `TaskCoopMatching` | 9 | retry from 1, unless the group came from a room (`+0xc2`) |
| 9-10 | `TaskCoopSession` | 0xb | result 4 gives up; others retry |
| 0xb | `TaskCoopStartGame`, then team setup `0x14107e240`, `TaskSyncTeamData`, event `0x107100f` starts the match | | |

A user cancel sends `CMD_CANCEL_COOP_GROUP_MATCHING` or
`CMD_CANCEL_COOP_MATCHING`, each `{pid}` only.

## Group matching

`TaskCoopGroupMatching` (vtable `0x14287b0c8`, Action `0x141137100`): state 0
(`0x1411373d0`) creates the watch `CmdWatchCoopGroupMatching` and then sends
`CMD_START_COOP_GROUP_MATCHING`. State 1 fails on a non-`NOERR` reply (line
`0xb4`). State 2 waits for `ctx+0x88 == 3`, and fails on 4, 5 or 6 (line
`0xce`). **There is no timer.**

`CMD_START_COOP_GROUP_MATCHING` (builder `0x141113290`): `pid`,
`matching_type` (`ONLINE_COOP` or `ONLINE_VSCOM_COOP`, and the myClub and
Matchday values), `com_level_min`, `com_level_max` (`VERYEASY`..`LEGEND`),
`retry_num`. The encoder has `is_good_reputation` and the builder leaves it
unset.

`CMD_WATCH_COOP_GROUP_MATCHING` (OnReceive `0x141114150`): `matching_state`
`SEARCHING` 1, `FOUND` 2, `FINISH` 3, `CANCEL` 4, `TIMEOUT` 5, `FAILED` 6
(table `0x1438014e8`). `FINISH` clears the own group and loads
`member_list[i]` for `i < member_list_num`. **`member_list_num` is the loop
bound and must be sent.** A member whose `is_owner` is `YES` becomes the host
(`ctx+0xf8`). `guest_kind` is `GUEST_NONE`, `GUEST` or `PLATFORM_GUEST`
(getter `0x141b9f7a0`). `com_level_min` and `com_level_max` are read against
`VERYEASY`..`LEGEND` (0..6, getter `0x141b9f6b0`).

**The server owes:** `NOERR` to the start, then one push to every member of the
new group: `result:"NOERR"`, `matching_state:"FINISH"`, `member_list`,
`member_list_num`, exactly one `is_owner:"YES"`.

## Co-op matching

`TaskCoopMatching` (vtable `0x14287b650`, Action `0x141137990`):

- The constructor (`0x1411377b0`) sets `ctx+0xc0 := 7` and creates the watch
  `CmdWatchCoopMatching` on every member, host or not. It also creates a
  `TaskSyncProgress` named "CoopMatching".
- State 0 (`0x141137ca0`) takes the host from the group's owner_pid when that
  is set. The own group must contain the host, or it fails at line `0xc3`. It
  then runs **the notice barrier** over the group's non-guest pids, with a
  30 000 ms limit (failure at line `0xe7`).
- State 2 (`0x141138130`): **only the host** sends `CMD_START_COOP_MATCHING`.
  The others wait.
- State 3 fails on a non-`NOERR` reply (line `0x112`).
- State 4 (`0x141137bb0`) waits for `ctx+0xc0 == 3` (`FINISH`) and fails on
  `CANCEL`, `TIMEOUT` or `FAILED` (line 300). **There is no timer.**

**The barrier** is `CMD_SEND_NOTICE {pid_list, data}` and the watch
`CMD_WATCH_NOTICE`, the PES 2013 pair under the same names (OBSERVED).
`pid_list` is the sender's own pid plus every pid it has heard from so far. The
client re-sends each time it learns a new pid, and it is done once it has heard
from every expected pid. The server relays `{result:"NOERR", data}` to every
pid in `pid_list`. The relay has to reach **the sender as well**: a group of one
online player can only complete from its own echo (INFERRED).

`CMD_START_COOP_MATCHING` (builder `0x1411139c0`, encoder `0x141dcb5f0`):

- `pid`, `retry_num` (manager `+0xc8`).
- `matching_type` (getter `0x141b9fa80`, table `0x1438011f0`): 0 `OC_QUICK`,
  1 `OC_RANK`, 2 `MYCLUB_RANK`, 3 `PES_LEAGUE`, 4 `ONLINE_COOP`,
  5 `MYCLUB_COOP`, 6 `ONLINE_VSCOM_COOP`, 7 `MYCLUB_VSCOM_COOP`, 8 `MATCHDAY`.
  Plain co-op sends `ONLINE_COOP`.
- `use_team_id`: the group's team `>> 14`; `0x3ffff` means none.
- `coop_player_info_list`: one element per own-group entry, guests included.
  Each is `{pid, is_good_reputation:"YES", guest_kind, user_id{pid,
  pname{name, xuid_one, psn_user_id{account_id, online_id, is_valid_cache},
  is_deleted}}, owner_pid}`.

`CMD_WATCH_COOP_MATCHING` (decoder `0x141dd2170`, OnReceive `0x141114960`):

- `group_list` is a list of group records. Each has `member_list`,
  `member_list_num`, `use_team_id`, `owner_pid` and `group_id`, all ints except
  the list. **`group_list_num` is the loop bound and must be sent.**
- `matching_state` is a string. The decoder stores it through `0x141be9300`
  rather than the usual string assign, which is why `coop-decoders.txt` types it
  `?`. It is read against table `0x1438014e8`: `CHECKALIVE` and `SEARCHING` give
  status 1 and load the groups, `FOUND` gives 2 and loads nothing, `FINISH`
  gives 3 and loads, `CANCEL`, `TIMEOUT` and `FAILED` give 4, 5 and 6.
  `CHECKALIVE` also makes the client send `CMD_SEND_COOP_ALIVE {pid, group_id}`.
- Loading: the own group is the one whose `member_list` holds the player's own
  pid, or index 0 if none does. The own side is **the player's own member's
  `side`** (`HOME` 0, `AWAY` 1, anything else `HOME`). Every other group goes to
  `ctx+0x90` with the other side, so exactly two groups are expected.
  `use_team_id` other than `0x3ffff` sets that side's team. Members load up to
  `member_list_num`, capped at 3. **Any** member of either group with
  `is_owner:"YES"` sets the host, and the last one wins.

**The server owes**, once two groups are paired, one push to every online
member of both groups: `result:"NOERR"`, `matching_state:"FINISH"`,
`group_list_num:2`, and two group records. Each record echoes its group's own
`use_team_id` and `owner_pid` (the group's leader), carries a `group_id`
chosen by the server, and gives every member of the group the same `side`,
`HOME` for one group and `AWAY` for the other. Exactly one member across the
whole push has `is_owner:"YES"`: the match host. The member records are the
quick-match `member` record (addresses, `ntl_nat_type`, `pname`) plus
`guest_kind`, `is_follow`, `coop_level` and `coop_manner` (`C`..`AAA`). All
INFERRED from the handler; the field set is OBSERVED.

`CMD_WATCH_COOP_MATCHING_CONDITION` (OnReceive `0x141115b60`) stores a manner
range and is not on the pairing path.

## After the pairing: the quick-match session with more peers (OBSERVED)

`TaskCoopSession` (vtable `0x14287be40`, Action `0x1411385a0`):

1. Creates the watch `CmdWatchGamerelayCheckRes`.
2. Fetches `GET_GAMERELAY` over HTTP (`0x141138d70`). `ERR_NOTFOUND` and
   `ERR_GAMERELAY_NOTENOUGH` give result 4, and the manager gives up. Answer
   `game_sycom:"P2P"`, as for quick match.
3. On `NOERR`, `0x141139660` builds the relay record. Its opponents are every
   member of both groups whose pid is not the player's own; `R+4` is the host;
   each side's leader is its `owner_pid`, or its first member when that is 0.
4. Runs **`TaskMatchSession`, the class quick match uses**, over the non-guest
   pids of both groups, own pid included: `CMD_GET_MATCHID`, the sync notices,
   `CMD_GET_SERVER_ENV`, the TURN list, the NTL mesh.
5. Sends `CMD_SET_GAMERELAY_CHECK_RES` and waits 30 000 ms for the verdict
   `CMD_WATCH_GAMERELAY_CHECK_RES`. The server must wait for **every**
   non-guest player of both groups, up to six, before it decides (INFERRED; the
   World's `ReportMatchCheck` already waits for every member of a room).
6. Sends `CMD_SEND_MATCHING_RESULT`.

`TaskCoopStartGame` (vtable `0x14287c4f8`, Action `0x14113a060`) then arms
`TaskWatchGameManager`, and with it `CMD_WATCH_GAMEADDPOINT`, as quick match
does (INFERRED). **Only the host** sends `CMD_SET_GAMEMEMBER` and
`CMD_SET_GAMEMEMBERENV`, the latter with both groups' members and sides. Then
come `TaskSyncManager`, `CMD_SET_GAMETEAM`, `CMD_GET_MATCHID` (the reply must
carry a non-empty `match_id`, line `0x1aa`) and `CMD_GET_COOP_MATCH_DATA` from
every player.

At the end of the match, `CMD_SET_COOP_MATCH_DATA` and
`CMD_SET_COOP_PLAYER_GRADE` are queued by functors beside `TaskWatchGame`
(vtables `0x14286f730`, `0x14286f798`). Both read `result` only; `ERR_CHEAT`
takes a branch of its own. The post-match menu (`0x1401d2e40`) sends
`CMD_GET_COOP_LEVEL_RESULT`, and `0x140d7b6f0` sends
`CMD_GET_GAMERESULTS_COOP` (INFERRED roles).

## Playing the COM (vs COM co-op)

Online Co-op, Casual Match, VS Settings "3 vs COM". Seen from two retail
clients: both send `CMD_SET_COOP_QUICKMATCHOPTION` and
`CMD_START_COOP_GROUP_MATCHING` (`matching_type:"ONLINE_VSCOM_COOP"`), get the
group's `FINISH` push, and the group owner then sends
`CMD_START_COOP_VSCOM_OPPONENT`, answered `NOERR` only. Before this section's
push existed, both stayed on "Searching for an opponent." Everything below is
OBSERVED in the code unless marked; the decompiled functions are in
`coop-vscom.c`.

**The manager skips co-op matching.** `TaskCoopMatchingManager` state 4
(`0x14107d0f0`) creates `TaskCoopVSComOpponent` (vtable `0x14287d458`, Action
`0x14113e980`) instead of `TaskCoopMatching`; its success (state 5 of the
manager) goes to state 9, `TaskCoopSession`, so the rest is the sequence above.
Its failure ends the manager.

**`TaskCoopVSComOpponent`.** The constructor (`0x14113e7b0`) creates, on every
member, the watch `CmdWatchCoopVscomOpponent` (`task+0x88`) and a
`TaskSyncProgress` (`task+0x80`). Then:

| state | runs | next |
|-|-|-|
| 0 (`0x14113ea50`) | the notice barrier over the group's non-guest pids, 30 000 ms. **Fewer than two non-guest pids fails** (line `0xbb`) | 1 |
| 1 (`0x14113f3c0`) | waits for the barrier; a failed one fails (line `0xcd`) | 2 |
| 2 | sets a deadline of now + 60 000 ms. If the player is the group's first entry (`0x141140490`, compares its pid with the first member's), creates `CmdStartCoopVscomOpponent` | 3, or 4 for the others |
| 3 (`0x14113f4d0`) | waits for the reply; any error fails (line `0xfd`) | 4 |
| 4 (`0x14113ef60`) | **waits for `ctx+0x9c == 1` and `ctx+0x94 < 2`, both set by the push below**; at the deadline it sets `ctx+0xc0 := 5` and fails (line `0x121`) | 5, success |
| 6-7 | failure: sends `CMD_LEAVE_ROOM` | |

So the opponent is a push, and its timeout is the client's own 60 seconds. The
reply carries only `result`. No answer to a refusal is needed: the client
leaves by itself.

**`CMD_WATCH_COOP_VSCOM_OPPONENT`** (decoder `0x141d078f0`, listed in
`coop-decoders.txt`; OnReceive `0x1410e4150`, vtable `0x142854488` slot 27).
Its effects on `ctx` (see the table at the top):

- `com_team.side`, read against `HOME`/`AWAY`, is the COM's side: `ctx+0x94`
  takes it, and the player's own side `ctx+0x5c` is the opposite. A value that
  is neither makes `ctx+0x94` 2 and leaves state 4 waiting.
- the host `ctx+0xf8` is the top-level `owner_pid`.
- `ctx+0xa4` takes `com_team.base_team_id << 14` in its upper 18 bits;
  `ctx+0xa0` takes `com_team.com_level` (`VERYEASY`..`LEGEND`, 7 if unknown);
  `ctx+0xc0 := 3` (co-op matching `FINISH`); `ctx+0x9c := 1`.
- `my_team` (`0x1410e4af0`) is read for its `base_team_id` alone; a value above
  `0x3ffff` stores -1.
- `com_team` (`0x1410e42e0`): when `com_team.pid` is -1 the loader stores only
  the team id. Any other value makes it load `team_data` as a squad, and it
  dereferences the first `coach_id_list` element before checking the count, so
  an empty list would fault (INFERRED from the code, not run). When `pid` is
  not 0, `pes_pname` is also loaded as the opponent's name (`ctx+0xc8`).
- A push whose `result` is `ERR_TEAM_NOTFOUND` (slot 10, `0x1410e40d0`) sets
  `ctx+0xc0 := 5` and `ctx+0x9c := 1`; nothing else is read from a refusal.
- The opponent group `ctx+0x90` is left empty. `TaskCoopSession`'s relay
  builder (`0x141139660`) iterates both groups by their size and takes a
  leader only from a non-empty one, so an empty COM group is safe there.

**What the server sends.** `crates/pes-era-keyvalue/src/pes2021_coop.rs`
(`vscom_opponent`), to every connection of the group, on the leader's
`CMD_START_COOP_VSCOM_OPPONENT`: `result:"NOERR"`, `owner_pid` the leader,
`my_team{team_name:"", team_name_short:"", base_team_id, team_name_commentary_id:0}`
and `com_team{side:"AWAY", com_level, team_name:"", team_name_short:"",
base_team_id, pes_pname{...}, pid:-1, team_name_commentary_id:0}`. No
`team_data`. CHOSEN values: the COM plays `AWAY` and the group `HOME`;
`com_level` is the lower end of the `com_level_min`..`com_level_max` the
leader sent; `base_team_id` is the request's `vs_team_id` and `my_team_id`
when it names a team, else a team the server deals (below); `pid` is -1 for
the reason above. The World (`coop_vscom`) takes the leader's group, opens a
room with a reservation for each member (the pairing's room, marked unranked),
and sends nothing at all for a request from anyone but the leader. The match id,
sync notices, relay verdict (both members), reports and
`CMD_WATCH_GAMEADDPOINT` are then the quick match's.

**Recorded: for the co-op profile (CHOSEN).** The match is recorded with the
group's leader as the home side, the other players as extras on the same
side, and the COM as the away side under profile 0, which is nobody's. The
room is unranked, so it moves no one-player rating, and the record counts
toward each player's `vscom_match` instead (see "Results and the co-op
profile" below). The result push lists the group's leader alone
(`player_count:1`), as the pairing's push lists whom the sides name.

**The server picks both teams.** In Casual Match the request names neither
side: `my_team_id` and `vs_team_id` both arrive as `0x3ffff` (OBSERVED, two
retail clients), and no team selection follows. The clients go from the push
straight to `CMD_SET_GAMEMEMBER`, `DATASYNC` and `CMD_SET_GAMETEAM`, whose
`home_team_id`/`away_team_id` are whatever the push named (OBSERVED: both
262143 while the server pushed `0x3ffff`). The client has no fallback:

- `my_team` (`0x1410e4af0`) shifts `base_team_id` into the upper 18 bits of the
  team word and stores it in the player's side slot (`0x14370c508 + side *
  0x11a8 + 0xe8`); `0x3ffff` becomes the all-ones "no team" word.
- Team setup (`0x14107e240`, manager state `0x15`) applies the own side's slot
  unconditionally (`0x141582ff0`), and the COM side's (`0x141583170` by id, or
  `0x141583140` with a squad) only when its upper 18 bits differ from the
  empty sentinel at `0x143528f44` (`0xffffffff` in the image). A COM side of
  `0x3ffff` is never set up.

With both sides "no team" the pre-match screen showed empty crests and
`[GK][C]` placeholder players, and the load ended in `LOAD_TIMEOUT`
(`CMD_SEND_ABNORMALEND` `MMGC_0002_0_262143_0x1b000605`, then
`CMD_SEND_GAME_RESULT` with `home_team_id`/`away_team_id` 262143 and
`CMD_LEAVE_ROOM` `MMGC_0002_0_262143`). The 262143 in the error code matches
the team id, but which function formats it was not found, so whether the
missing team caused the timeout or only rode along (the game relay's port
10/12 delivery was also wrong in that run, `docs/konami-game-relay.md`) is
not settled.

So the server deals a team to every side the request leaves at `0x3ffff`
(`deal_teams` in `pes2021_coop.rs`, CHOSEN): one of Manchester United,
Arsenal, FC Barcelona, PSG, Juventus and FC Bayern München, ids 100, 101,
108, 114, 120 and 127 in the game's own `Team.bin` (READ from a retail
install), picked by the match's room so every member is told the same pair,
and never the other side's team. A side that names a team keeps it. That
`base_team_id` is the `Team.bin` id is INFERRED from the loaders shifting it
straight into the team word. The co-op pairing push (`CMD_WATCH_COOP_MATCHING`,
`use_team_id` per group) deals the same way, since its handler also sets a
side's team only for a value other than `0x3ffff`. Which teams Konami's
server dealt is not known. `CMD_GET_MYCLUB_VSCOM_OPPONENT` (MyClub's COM
squad) is a different command and untouched.

## Co-op rooms

Entering a room (processes `OnlineCoopCreatejoinRoom` and `OnlineCoopJoinRoom`,
update `0x1413705b0`), in order (OBSERVED):

1. `TaskCoopRoomMain` and `TaskCoopRoomSendMemberState` are created.
   `TaskCoopRoomWatch` (`0x141136d90`) then creates the watches
   `CmdWatchCoopRoomOption`, `CmdWatchBreakupCoopRoom` and
   `CmdWatchCoopRoomToMatchingMember`. All three exist before the create or
   join goes out.
2. `CMD_CREATEJOIN_COOP_ROOM` (reply: `room_id`, an int) or
   `CMD_JOIN_COOP_ROOM {pid, room_id, password, is_invite}`. A failed join is
   told apart only for `ERR_PASSWDEMPTY` and `ERR_PASSWDINCORRECT`; every other
   refusal is the generic command error.
3. `CMD_REQWATCHL_COOP_ROOM_MEMBER {pid, room_id}`.
4. `CMD_GET_COOP_ROOM_OPTION {pid, room_id}`.
5. **`CMD_GET_CLAN_INFO`** for the room's owner, `owner_id = {pid, pname}`,
   taken from `basic_settings.clan_owner_info.pid`. **Any non-`NOERR` reply,
   `ERR_NOT_EXISTS` included, ends the entry as a command error** (join process
   state 9, `0x141370040`). The handler (`0x141134330`) only copies
   `clan_info`'s name into the room. `NOERR` with no `clan_info` should be
   harmless (INFERRED). The same fetch runs again on room events `0x10` and
   `0x11` (`0x140ce2e80`).
6. The room screen waits until the member list holds the player's own pid with
   `list_num` other than 0 (`0x141371040`).

Request records use the writer `CMD_SEND_IPANDPORT_NTL` uses (`0x14115b8d0`),
whose records were observed as maps serialised into `str`. `CMD_CREATEJOIN_COOP_ROOM`
and `CMD_SET_COOP_ROOM_OPTION` send `basic_settings {room_id, room_name,
clan_name, clan_owner_info{pid, pname{...}}, is_follow, is_com_match,
is_use_chat, is_same_level, team_level, coop_level, is_same_manner,
coop_manner, room_entry_restriction, password, lang}` and `match_settings
{user_team_id, enemy_team_id, cpu_level}`. That nesting is INFERRED from key
order and matches the reply decoders. Create also sends `kind` (0 `COOP` for
plain co-op).

**Member list.** `CMD_REQWATCHL_COOP_ROOM_MEMBER`'s OnReceive (`0x141144130`)
does **not** use the generic list-watch merge that ordinary rooms use. It
clears the list and rebuilds it from all of `list_data`, sets the count from
`list_num`, and reads neither `list_type` nor `list_key_name`. **Every push must
therefore carry the whole list.** A member is `{player_index, user_info{pid,
pname}, is_owner, coop_level (int), is_clan_member, is_follow, is_guest,
guest_info, is_ready}` (converter `0x14107baf0`). The client finds the owner by
comparing its own pid with `clan_owner_info.pid`, not by `is_owner`.

**Option push** `CMD_WATCH_COOP_ROOM_OPTION` (`0x141143840`): `room_phase`
(below) and `is_game`. Only while `is_game` is not `YES` does it apply
`basic_settings`, `match_settings` and the countdown: `is_start_count_down:YES`
with `countdown_end_time`, or `is_stop_countdown:YES`. `is_start_matching` is
read nowhere. `CMD_WATCH_BREAKUP_COOP_ROOM` only posts the break-up event.

**Room to matching** (`TaskCoopRoomMain` `0x141081bd0`, event handler
`0x141082610`, `TaskCoopRoomSendMemberState` `0x141083310`):

- Each member sends `CMD_SET_COOP_MATCH_READY {pid, room_id, is_ready}`. When
  the countdown expires the client sends `is_ready:YES` by itself.
- Once every member is ready and there are enough of them (`0x141076530`), the
  **owner alone** sends `CMD_SET_COOP_ROOM_TO_MATCHING {pid, room_id,
  to_match_pid_list}`, a plain int array of the non-guest members' pids.
- Each member then needs **`CMD_WATCH_COOP_ROOM_TO_MATCHING_MEMBER` with
  `player_index_list`, a plain MessagePack array of ints** (not records): the
  `player_index` of every member going. A member whose own index is absent
  stays in the room. A listed member checks the subset (`0x1410765b0`) and moves
  on to `Online/CoopMatch/CoopProcessEndRoomToMatching`, and from there to
  co-op matching with the room as its group (`0x1413a41c0`: the room's members
  become the own group, and the room owner becomes owner and host).
- `CMD_RETURN_COOP_ROOM {pid, room_id}` brings a member back afterwards.
  `CMD_REQWATCH_ERROR_COOP_ROOM_TO_MATCHING` is sent only in myClub co-op.

## Main menu

`CMD_GET_COOP_MAINMENU_INFO {pid, online_mode, is_check_season_end}`
(`0x141132b40`, reply `0x141132c10`, process `0x141387f10`). `NOERR` enters
co-op, and any error leaves the co-op menu. `is_coop_banned:YES` makes one
extra call and still proceeds. `is_season_end:YES` loads the division fields,
and `NO` zeroes them. **A safe answer is `NOERR`, `is_coop_banned:"NO"`,
`is_season_end:"NO"`.**

## Enumerations (OBSERVED, getter / table)

- `room_phase` `0x141b9f770` / `0x143800860`: 0 `DATASYNC`, 1 `TEAMSELECT`,
  2 `MATCHMENU`, 3 `GAMELOAD`, 4 `ENTRY`, 5 `1ST`, 6 `1ST_15MIN`,
  7 `1ST_30MIN`, 8 `BREAK1`, 9 `2ND`, 10 `2ND_15MIN`, 11 `2ND_30MIN`,
  12 `BREAK2`, 13 `EX1ST`, 14 `BREAK3`, 15 `EX2ND`, 16 `BREAK4`, 17 `PK`,
  18 `END`. No match reads as 0.
- `team_level` `0x141b9fb40`: 0 `TEAM_POWER_NONE`, 1..5 `TEAM_POWER_LV1`..`LV5`,
  6 `TEAM_POWER_ANY` (an unknown value reads as 6).
- `coop_level` in room settings, a string, `0x141b9f650` / `0x143800be8`:
  0 `NONE`, 1 `UNDER_10`, 2 `OVER_10`. In member records it is an int.
- `coop_manner` `0x141b9f800`: 0 `C`, 1 `B`, 2 `A`, 3 `AA`, 4 `AAA`.
- `room_entry_restriction` `0x141b9f670` / `0x143800a48`: the client writes
  `NONE`, `PASSWORD` or `CLAN_MEMBER`; `INVITE` is in the table and never
  written.
- `cpu_level` and `com_level_*` `0x141b9f6b0`: 0 `VERYEASY`, 1 `EASY`,
  2 `NORMAL`, 3 `HARD`, 4 `VERYHARD`, 5 `HARDEST`, 6 `LEGEND`.
- room `kind` `0x141b9f690`: 0 `COOP`, 1 `MYCLUB_COOP`, 2 `PESLEAGUE`,
  3 `MYCLUB_PESLEAGUE_COOP`, 4 `EVENT_COMPE`, 5 `EVENT_COM_COMPE`.
- `error_kind` `0x141b9f680`: 0 `NOERR`, 1 `NOT_ENOUGH_PLAYER`,
  2 `INCLUDES_RENTAL`, 3 `RED_CARD`, 4 `CONTRACT`.
- `side` `0x141b9f760`: 0 `HOME`, 1 `AWAY`, then `COOP`, `MYCLUB_COOP`, ...
- `lang`: a 20-entry locale table whose getter was not resolved. Echo what the
  creator sent.

## What this server does

Built from the reading above (`pes_world::coop`, the World's
`world/coop_ops.rs`, and `crates/pes-era-keyvalue/src/pes2021_coop.rs`), and
tested through the real handler chain (`crates/pes-era-keyvalue/tests/pes2021_coop.rs`).
Co-op matches were played to full time with two retail clients; see
`docs/titles.md` (PES 2021, co-op rows).

- `CMD_GET_COOP_MAINMENU_INFO`: the safe answer above.
- `CMD_GET_CLAN_INFO` for an owner with no clan: `NOERR` and no `clan_info`.
- `CMD_SEND_NOTICE`: relayed as `CMD_WATCH_NOTICE` to the named players who
  share a group, a co-op room or a room with the sender, and always to the
  sender itself.
- Group matching gathers solo searchers **two at a time** (CHOSEN; nothing read
  says how Konami's server sized them) and pushes `FINISH` with the first as
  leader.
- Co-op matching pairs the longest-waiting group **of the same number of
  entries** (CHOSEN, so a match is two against two or three against three).
  The group that waited longer plays `HOME` and its leader hosts. The entries
  kept are the ones the leader listed that belong to the group, capped at
  three. Every player of both groups then holds a reservation in a room marked
  as a pairing's, so `CMD_GET_MATCHID` (one id, `upload:YES` for the host),
  the sync notices, the relay verdict (which waits for every player of both
  groups), the match reports and `CMD_WATCH_GAMEADDPOINT` are the quick
  match's.
- A member cancelling or disconnecting ends its group, and the rest are pushed
  `CMD_WATCH_COOP_MATCHING` `FAILED`, since no co-op wait on the client times
  out by itself.
- Co-op rooms hold **three entries**, guests included (CHOSEN, the group cap:
  a room goes to matching as one group). The owner leaving ends the room, with
  `CMD_WATCH_BREAKUP_COOP_ROOM` to the rest (CHOSEN). Places are stable while
  their holder stays.

## A player who stops playing

Seen in the first full co-op match (Casual Match 3 vs COM, two retail
clients, 2026-10-02): one client had no input. It sent
`CMD_SEND_ABNORMALEND reason="NO_OPERATION" error_code="VIXT2255_0x1a000000"`
about two minutes in. The server took that as the match's end and pushed
`CMD_WATCH_GAMEADDPOINT` `gameend_reason:"DISCONN"` to both. The other client,
which was playing, then ended too, with `CMD_SEND_GAME_RESULT`
`abnormalend_reason:"NOERR" error_code:"OLXH_0005"`, at 0-1 in the first half.

Read from `PES2021.exe` (OBSERVED unless marked):

- An error code's four letters are a hash of the source file's path
  (`0x141158ce0`, `error-code.c`).
  Hashing every path string in the image gives `VIXT` =
  `Shared\pes\Game\Match\Online\MatchOnline.cpp` and `OLXH` =
  `OnlineMode\Task\OnlineModeTaskWatchGame.cpp`, and reproduces the known
  `GNCX`, `MMGC`, `EYRH` and `MXNV`.
- `VIXT2255` is line 2255 of `MatchOnline.cpp`, logged by `0x142145680`
  (slot 88 of the vtable at `0x142bfd898`). It runs once per match (flag
  `+0x11`) and hands the match's abnormal-end listener (`0x143809138`, slot
  3) reason 5, `NO_OPERATION` in the table at `0x141b9f510`, and code
  `0x0a000000`. The watchdog `0x142146150` checks the same flag and ends the
  match with reason 5 and no further wait. So inactivity is detected on the
  idle machine itself, and that machine calls the match off for itself.
- `OLXH_0005` is `TaskWatchGame` (`0x1411253e0`) logging number 5 at line
  `0xba`: the result push arrived and its `gameend_reason` (`G+0x86c`) was
  neither `NORMAL_END` (0) nor `INJURY` (4). The task then goes to state 2 and
  posts `Online/Match/ProcEnd`, which ends the match on that machine. **The
  server's `DISCONN` push, sent on the idle player's report, is what ended the
  match for the player who was still playing.**
- Not read: whether the remaining players can play on once a peer has left.
  The frame advance waits for every active player slot
  (`docs/konami-game-relay.md`), and whether a leaving peer's slot is
  deactivated was not traced. The client has a per-member co-op status table
  (`0x143802998`: `COM`, `NO_USER`, `GUEST`, `GIVUP_OTHER` ...
  `NO_OPERATION_OTHER`, `NO_OPERATION_MYSELF`, `NOMATCH`) that suggests a
  result names each member's own ending (INFERRED from the names; its users
  were not found).

**What the server does now.** In a co-op match that has kicked off, a give-up
or an abnormal end from one player while another player of the match is still
in it is that player leaving: it alone is sent the result push, it is marked
as having left, and the match goes on (`World::coop_player_left`). The match
ends at the next report that would end any match: full time from a player
still in it, or the last remaining player's own abnormal end. If the others
cannot play on, their clients end the match themselves, which is the report
that concludes it. Before kickoff, an abnormal end still ends the match for
everyone, as for any room.

## Results and the co-op profile

Online Co-op > CO-OP Stats > CO-OP Profile sends `CMD_GET_COOP_PROFILE pid=<pid>`
(own or another player's). It is a World read (`Command::GetCoopProfile`,
answered with `Message::CoopProfile`, handled in `crate::pes2021_social`
beside `CMD_GET_PLAYERINFO`). The reply is `user_info {pid, pname}` and
`coop_profile_data` (decoder `0x141c69830`).

Every co-op match the World pairs is recorded (`pes_world::records`, "Co-op
matches"): the side leaders as home and away, every other player of both
groups as an extra on its side, and for vs COM the COM as away under profile
0. The record carries `coop {vs_com, left}`. Co-op is unranked (CHOSEN): it
moves no one-player rating or division, which before this the leaders of a
co-op match against another group had. The counting rules, all CHOSEN:

- a player who left is charged a walk-out and credited nothing;
- everyone else is credited one match (`online_match` against a group,
  `vscom_match` against the COM) and level points, unless the match is a no
  contest (everyone ended it abnormally);
- 10 points a match, 5 more for a win; a level every 100 points, from 1 to 99;
- the courtesy rating `coop_manner` starts at `A`; more than one walk-out in
  ten matches gives `B`, more than one in four `C`; no walk-out in 20 or more
  matches gives `AA`, in 50 or more `AAA`.

The profile sends `coop_level`, `coop_level_point` (all points ever earned),
`online_match`, `vscom_match`, `coop_manner`, and `is_follow` and `follower`
from the follow table. `match_data_size` and `match_data` are the blob the
player last sent with `CMD_SET_COOP_MATCH_DATA` (stored by
`crate::pes2021_settings`, read back by `CMD_GET_COOP_MATCH_DATA`). That
this blob is what the profile shows as playing styles is READ (2026-10-05):
`CMD_SET_COOP_MATCH_DATA`'s prepare step (`0x1411173c0`) sends the 0x1e0
bytes of the game's co-op record at `+0x3f110` as `match_data`, and
`CMD_GET_COOP_MATCH_DATA`'s handler (`0x141117040`) writes the reply's back
there; the profile handler (`0x1410c1030`, command object
`CommandObjectCmdGetCoopProfile`) copies `coop_profile_data` with up to
0x200 bytes of `match_data` (`0x14103ccd0`, bytes at `+0x5c`), and the
profile screen (`0x140cf48e0`) reads the same bytes as floats: "Co-op
Playing Styles" (`0x3a200da`) lists the top three of the first 33 above a
threshold, "Co-op Playing Skills" (`0x3a200db`) those of the 21 from float
70. So the blob round-trips untouched, which is what this server does. `CMD_GET_PLAYERINFO`'s `coop_profile_data` sends the same numbers. The
counters are SQLite columns of `profile_stats` and survive a restart.

In the first co-op match neither client sent `CMD_SET_COOP_MATCH_DATA`,
`CMD_SET_COOP_PLAYER_GRADE` or `CMD_GET_COOP_LEVEL_RESULT`: the match was
called off, and the functors that send the first two are queued beside
`TaskWatchGame` (above), so a match played to full time is expected to send
them (INFERRED). Until a client has sent its match data, the profile has no
playing styles to show.

### Levels, courtesy ratings, the level result and grades (built 2026-10-04)

Read from the client:

- `CMD_GET_COOP_LEVEL_RESULT`'s `status` is looked up in table
  `0x143802990` (filled by the static initializer `0x140221690`, read
  through `0x141bae090` by the list converter `0x14107fb10`; an unknown
  spelling reads as index 0): `FINISHED COM NO_USER GUEST GIVUP_OTHER
  GIVUP_MYSELF DISCONNECTION_OTHER DISCONNECTION_MYSELF ABNORMALEND_OTHER
  ABNORMALEND_MYSELF FORFEITEDGAME_OTHER FORFEITEDGAME_MYSELF
  NO_OPERATION_OTHER NO_OPERATION_MYSELF NOMATCH`. The level screen
  (`OnlineCoopLevelChange`, vtable `0x14277a7e8`; its reader `0x140d84c60`)
  matches a slot with no player (`pid` -1) to a `COM` line and a guest to a
  `GUEST` line.
- `CMD_SET_COOP_PLAYER_GRADE` (request builder `0x141117780`) sends the
  player's own side in `grade_list` and the other side in
  `oppo_grade_list`, each up to three `(pid, grade)` pairs of ints, empty
  slots skipped.
- The result codes `ERR_COOPLEVEL_NOTMET` and `ERR_COOPMANNER_NOTMET` are
  the client's (table `0x1438027f8`), and its room texts say a room can be
  limited by Co-op Courtesy Rating and refuse a player without it
  (`0x4640054`, `0x4640011`). The help texts say a co-op level can also go
  down when a player earns less than is standard for its level
  (`0x790128`, `0x7e01ff`); this server's levels only rise (CHOSEN, as
  before).

Built:

- The room member list and the pairing push carry each player's own
  `coop_level`, and the pairing push its `coop_manner`; a guest's are a
  newcomer's (CHOSEN).
- A room with `coop_level` `UNDER_10` admits levels below 10 and with
  `OVER_10` levels of 10 and above, whatever `is_same_level` says; with
  `is_same_manner` `YES`, `coop_manner` is the lowest rating admitted
  (both CHOSEN from the names). OBSERVED 2026-10-07: "Lv. 9 or below"
  sends `UNDER_10` with `is_same_level` `NO`, and "Same Lv. or higher"
  courtesy sends `is_same_manner` `YES` with the owner's rating. Anyone
  else is refused with the client's code, which the client shows as its
  own message (both seen).
- `CMD_GET_COOP_LEVEL_RESULT` lists every player of the asker's last co-op
  match (CHOSEN: the request's `match_id` is the room's, which the record
  does not keep) with `FINISHED`, `DISCONNECTION_MYSELF` for a player who
  left, or `ABNORMALEND_OTHER` when nobody was credited, the match's points
  (`point` and `evalution`), `reference` the base points of a match, the
  player's total points and level before and after; vs COM adds a `COM`
  line with `pid` -1. Guests are not in a match record, so no `GUEST`
  line is sent. Through the World (`CoopCommand::LevelResult`).
- `CMD_SET_COOP_PLAYER_GRADE`'s grades are kept as the giver's player
  record (`pes2021.coop_player_grade`, `pid:grade` lines); nothing reads
  them back, since what the client shows a grade as is not read.

Seen on two clients 2026-10-07 (`STATUS.md`): grades are sent after a 3 vs
COM match (`grade_list` both players, `oppo_grade_list` empty), the room's
member list shows each player's co-op level, and the room list its entry
requirements. Neither client asked for `CMD_GET_COOP_LEVEL_RESULT` after a 3
vs COM match played to full time; what makes the client ask is not read.

The co-op main menu's `is_exist_owner_clan` (READ, kept as a flag by
`0x141132c10`) is YES for a clan's leader (`CoopCommand::MainMenu`); without
it the room setup refuses a clan's owner as clanless (OBSERVED). A room's
options are answered by `room_id` for a player not in it, which the client
asks before joining from the room list (OBSERVED).

Not done: `room_phase` and the room countdown are not sent;
`CMD_GET_IS_JOIN_COOP_ROOM` is schema-acknowledged only. The playing styles
the profile shows are `match_data` (READ, above).

Live check: after a 3 vs COM match played to the end, the level screen
shows each player's points and level (a player crossing 100 points goes
from level 1 to 2); a co-op room created with the level filter "Over 10"
refuses a new player with the client's own message, and with a courtesy
filter of A refuses a player rated B or C; the room member list shows each
player's level.

The fastest verification is the case that needs no group matching: two clients,
each with a second pad signed in as a guest, each searching quick
co-op.
