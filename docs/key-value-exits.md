# PES 2010-2021: every way out of a match, and what the server owes

The PES5/PES6 audit (`docs/pes5-pes6-parity.md`) found that this server had
built each flow's normal path and not its exits: a player abandoning in a
particular state, an owner leaving during setup, a drop before kickoff. The
key-value titles were built the same way, with no recorded traffic to check
against for most of it. So the client is
the reference. In 2026-09 every online state of the PES 2013, 2017 and 2021
clients was enumerated from their code, each with every way out (cancel,
leave, owner leaving, opponent leaving or dropping, timeout, relay failure,
connection drop), what the client sends, what it waits for and what it does
on silence, and this server was checked against each.

Labels as elsewhere: **observed** (a capture or a real client run),
**inferred** (read from the client's code), **chosen**.

## The root cause most gaps shared

The World followed a match through two fields only the fixed-binary flow
set: the room's match id and its playing phase. The key-value reports set
neither, so every rule written against them was dead for 2010-2021: a player
who dropped mid-match was never charged, the room was never reset after a
match with no end report, and the guard on owner-change pushes never fired.
A key-value match is now followed by its own fields (sides reported,
kickoff, result sent), and `World::key_value_walkout` concludes one a player
leaves or drops out of.

## Fixed

| Gap | Titles | Evidence |
|-|-|-|
| A rematch's first player to press Start passed the entry gate alone and waited in a peer sync with no timer: taking part was never cleared after a match | 2013 | observed (no `ENTRY_GAME entry=FALSE` after a match), inferred (gate `0x6228d0`, sync `0x64fbe0`) |
| A player who dropped or left mid-match was never charged; a match was recorded only if the survivor's client got its own forfeit report out | 2013, 2017, 2021 | inferred |
| A search the client ended on its own timer (190 s on 2013, 300 s on 2017/2021) kept its reservation, and the next search was refused, silently | 2013, 2017, 2021 | inferred (`0x10e4980` on 2013) |
| A player seated in a pairing whose match never happened could not search again | 2013, 2021 | inferred (`0x62ea20` on 2013) |
| A refused search was silent: 300 s of "Searching" on 2017/2021, a 40 s timeout on 2013 | 2013, 2017, 2021 | inferred (`matching_state` enum `0x46c1fa7` on 2017) |
| A pairing that lost a member was offered to the next searcher; its survivor was told NOERR into a match with nobody | 2013, 2021 | inferred |
| A member leaving during the relay check left the rest to wait 30 s and give up, where a retry was owed | 2017, 2021 | inferred (`0x3559b06` on 2017) |
| A pair that could not connect was paired again at once, round after round | 2017, 2021 | observed (132 rounds in one session) |
| Quick Match, myClub and Divisions searches paired with each other | 2017, 2021 | inferred |
| Quitting (`CMD_SEND_ABNORMALEND reason=GIVEUP/EXIT`) was a no contest | 2017, 2021 | inferred (`0x324a01a`, `0x3249f28` on 2017) |
| A match that failed to load was recorded as a 0-0 no contest | 2017, 2021 | inferred |
| A player whose own log held a code was never seated, so its reports were refused and its match unrecorded | 2021 | inferred, observed |
| A client that missed its result asked again (`CMD_REQ_GAMEADDPOINT`) and got nothing | 2017, 2021 | inferred (`0x379ebe8` on 2017) |
| Refused co-op searches were silent, and co-op waits have no client timer | 2021 | inferred |
| A group search after a failed group barrier was ignored | 2021 | inferred |
| A rename got no reply | 2010-2013 | read from the bridge |
| Chat was never answered to its sender, read `text` where the client sends `statement`, delivered fields the client does not read, and went to the whole block from a room | 2010-2013 | inferred (`FUN_00559fd0`, `FUN_005587a0`) |
| The owner's leaving was never announced | 2010-2013 | inferred (`0x622b00`) |
| The rest of the block, and the owner, never saw a room fill | 2010-2013 | read from the bridge |
| A two-player room took a third | 2010-2013 | observed (`max_players=2` in the request) |
| Every room refusal was `ERR_REFUSED` where the client's table names the reason | 2010-2013 | inferred (`command-errors.txt`) |
| Refused entries, searches, accepts and cancels timed out instead of being answered | 2013 | inferred |
| A member who left stayed in the room player list: `ADD` never removes | 2013 | inferred (`0x12fd870`) |
| A join was answered under the create command's name | 2010-2012 | read from the bridge |
| A Friendly Match lobby room match moved rating, division, points and win/draw/loss, when the lobby's own in-room help text says it has "no effect on your overall rankings"; kept in history either way, and a walkout still counts a disconnection (chosen) | 2010-2013 | observed (rating moved 500 to 516/484 on a walkout, two retail clients, 2026-09-30) |
| `CMD_GET_PLAYERINFO`'s `rank` was never read off the profile, so Rank and Rating showed "-" for every played profile | 2010-2013 | observed (two retail clients, 2026-09-30) |
| The block list was empty, so the client went to "block not found" and never reached a lobby room | 2017 | inferred (`0x400b31a`, `0x3536f38`) |
| Nothing moved a lobby room on after the owner started: every member waited on the room screen with no timer | 2017 | inferred (`0x34a43b0`, `0x34a540b`, `0x34a5e5f`) |
| A new owner was never appointed, so it never took the room over | 2017 | inferred (`0x3542f4c`, `0x34a4ba6`) |
| Room notices, how members share their teams, were dropped | 2017 | inferred (`0x34a55ee`, `0x34a5aac`) |
| A connection that died without a close held its seat for ten minutes | 2013, 2017, 2021, PES6 | observed (every client sends at least every 48 s; the idle limit is now 120 s) |
| A cancelled Quick Match search got no `CANCEL` on the matching watch, and no `SEARCHING` before it, so the cancel could not be sent or could not end the task | 2017 | inferred (watch handler `0x354c8cc` to `0x354cb49`, wait `0x3558f62`, give-up `0x355a695`); same fix as 2014 to 2016, 2018 to 2021, which were observed |
| A goal reported by both players counted twice: a 0-1 match was stored 0-2 | 2017, 2021 | observed (PES 2017, two clients, 2026-09-30: both sent `CMD_ADD_SCORE` with the same `gtimer`) |

## Open

Each needs something the code cannot give: a real client run, or a decision
Konami made on its server that the client does not record.

1. **Two players who lose each other while both stay connected.** Both report
   a forfeit and the first report wins. The client has a way to tell the cases
   apart (`CMD_WATCH_FORFEITEDGAMEEND` pushed to the other player, answered by
   `CMD_REQ_FORFEITEDGAME_REPLY`), but what Konami decided from the reply is
   not in the client. (2013)
2. **The guest leaving at the entry gate** leaves the owner on "Establishing
   communications" until it cancels by hand; what Konami sent to release it is
   not in the client. (2013)
3. **Co-op results** are recorded for every player of both groups (the side
   leaders as home and away, the others as extras), while the client keeps
   co-op results apart and that view is not served. (2021)
4. **PES 2017 lobby rooms**:
   - what the room menu's "change owner" entry sends, if anything: read in
     2026-10 as nothing (see "PES 2017 rows read 2026-10-30"), a client run
     settles it;
   - whether a non-owner needs `CMD_WATCH_DECIDE_GAMEENV` to leave the
     settings screen (the push is sent; see the same section);
   - which room states the client needs pushed after `SETENV`, beyond waiting
     again once the result is in.

   The client cannot send a kick request at all: the name is in its error
   table only.
5. **PES 2010-2012** carry only what PES 2013 was read to need; no client of
   those years has connected.
6. **`CMD_GET_PLAYERINFO`'s `disconnect_rate` and `skill_level`/`div`.** Both
   rendered broken on a retail client (2026-09-30): "No String" and blank. The
   lookup (`FUN_010f97b0`/`FUN_010f96e0`) reads static tables, pointers at
   `0x16908f8[id]` and counts at `0x1501a58[id]`, and they are populated in
   the dump: `0x1c` `LOW_RATE`..`HIGH_RATE`, `0x2f` `C`..`AAA`, `0x61`
   `BEGINNER`..`SUPERSTAR`. The replies now send those entries
   (`crates/pes-era-keyvalue/src/pes2013_division.rs`); PES 2013 has no `div`.
   Not yet checked on a retail client.
7. **Cosmetic**:
   - the abnormal-end reason is not passed to the peer, and neither are the
     injury and own-goal end watches;
   - fouls and play time are dropped;
   - the match id sent to 2017/2021 is the room id.
8. **Cancelling a search after a failed pairing leaves the client searching.**
   OBSERVED 2026-10-07, two PES 2021 clients, myClub Ranked Match: a pairing
   that failed peer to peer (`CMD_SET_GAMERELAY_CHECK_RES` `ER_MATCHING_RETRY`,
   `failed_reason` 1, then `CMD_SEND_MATCHING_RESULT` `MXNV_0013`) put one
   client back on "Searching for an opponent" with a new `CMD_START_MATCHING`.
   Its cancel ("Cancel?" > Yes) sent `CMD_CANCEL_MATCHING`, answered `NOERR`,
   and the screen stayed on the search with the spinner turning; no later
   request came and no button was taken until the client was closed. The
   search was the client's retry (`docs/pes2021-matching-sequence.md`, state
   `0x10`, code 8: leave the room, `PrepareNtl`, a new `CMD_START_MATCHING`).
   The candidate the client waits for is a `CMD_WATCH_MATCHING` with
   `matching_state` `CANCEL`, which its handler (`0x141105840`) turns into
   status 8 and `ERR_MATCHING_CANCELED` (READ); this server sends nothing
   after a cancel. READ 2026-10-30: the retry's cancel does wait on it. The
   retry (`0x18`) goes back to state 0, which resets the matching status and
   re-enters the same searching wait (`0x141120d10`) the first search used; that
   wait leaves only when the status is not 0, 1 or 4, the cancel reply decoder
   (`0x141d27990`) reads `msgid`, `rqid` and `result` only and so changes no
   status, and status 8 from the `CANCEL` push takes the fail state
   (`0x141120290`), which sends nothing at status 8. This server has sent the
   push on every cancel since 2026-10-20; test
   `a_cancel_after_a_retried_search_gets_the_cancel_push`. Not rerun on a
   client after a failed pairing. (2021)

## PES 2017 rows read 2026-10-30

Static reading of `PES2017.exe`; no client was run. Grades: READ (a function
or data file was read), INFERRED (follows from what was read), CHOSEN.

### Room "change owner" entry

- READ: the room main menu's `04_ownerchange` event leads to flow node
  `Online/Lobby/LobbyRoomOwnerChange` (`dt16_win.cpk`). It is a `menu` node
  whose only events are `proceed` and `return`, both back to
  `LobbyRoomMain`; no `command` node follows it.
- READ: its class `OnlineLobbyRoomOwnerChange` (factory `0x321d4d3`, vtable
  `0x23dff74`) overrides none of the menu base class's handlers; the same
  holds for the room settings classes. No other archive mentions it.
- READ: no command in the client's 314-name vocabulary names an owner, an
  appointment or a kick that is sent, and no command's request fields carry
  an owner (`crates/pes-era-keyvalue/tests/pes2017_room_commands.rs`).
- INFERRED: the entry sends nothing. The server's only owner change is the
  appointment on the owner leaving (`AppointOwner` to the new owner,
  `OwnerChanged` to the rest), which is BUILT.

Client checklist (two clients, a Free lobby room; owner A, member B):
1. A opens the room menu and picks "change owner", then confirms or backs out.
   If the server log shows no new request from A, the entry sends nothing
   (confirms the read). If a request appears, record its `msg` and fields:
   that is the command to build.
2. Whatever A sees (a member list, a dialog), note it: a list that cannot
   complete is the client waiting for a push that does not exist.
3. A leaves. B must receive `CMD_WATCH_ROOMSTATE` `AppointOwner`, show as the
   owner and be able to start a match (confirms reappointment).

### Non-owner and `CMD_WATCH_DECIDE_GAMEENV`

- READ: the watch's command objects (`CmdWatchDecideGameenvFree`,
  `...ForLobbyMulti`, `...Base`) have identical handler tables
  (`0x20c27dc`, `0x20c2854`, `0x20c2764`): the Free lobby decodes the push the
  way Team Play does.
- OBSERVED (2026-10-07, Team Play): with the push sent on the owner's
  `CMD_SET_GAMEENV`, the guest showed the owner's Match Time and played the
  match. Not seen without it.
- INFERRED: members move on at the owner's start by `CMD_WATCH_ROOMSTATE`
  `StateChanged` (`0x34a43b0`, `0x34a540b`, `0x34a5e5f`).
- Open: whether the client needs the push to leave the settings screen was
  not settled by reading.

Client checklist (Free lobby, owner A, member B):
1. B joins, A changes Match Time and confirms. B's room details must show
   the new time. Shown: the push is decoded and applied. Not shown while the
   server log lists the push: the Free lobby ignores it.
2. A presses Start. B must leave the room screen for team select with no
   action. Stays put: a push after `SETENV` is missing; note the last request
   B sent.
3. Repeat 2 with A never having changed the settings (no `SETENV`). If B
   moves on, the push is not needed to leave.

### Quick Match cancel

- READ: the matching watch (`CMD_WATCH_MATCHING`) handler maps
  `matching_state` through the enum names `SEARCHING`, `FOUND`, `FINISH`,
  `CANCEL`, `TIMEOUT`, `FAILED` (table `0x26e10dc`): `SEARCHING` sets status 1,
  `FINISH` 2, `CANCEL` 6, `TIMEOUT` 8, `FAILED` 9, and all but `SEARCHING`
  and `FOUND` raise the changed flag (`0x354c8cc` to `0x354cb49`).
- READ: the quick-match task's search wait (state 7, `0x3558f62`) leaves when
  status is 2, or on the changed flag with any other status (into the
  give-up state), or after 300 s. The give-up state (`0x355a695`) creates
  `CmdCancelMatching` only for status 1 (site `0x355a741`, the only one in
  the image), `CmdLeaveRoom` for other statuses but 6, 8 and 9, and then
  ends the task.
- READ: the flow node `QuickSearching` goes to `QuickProcessCancelSearching`
  on Cancel; that process waits for a task-finished message (`0x378c0fc`)
  before it proceeds back to Matchmaking Settings.
- INFERRED: the user's Cancel reaches the task through the changed flag
  or status, and reaches status 1 only if `SEARCHING` was pushed, as on
  2018 (observed there).
- BUILT: `SEARCHING` after a search and `CANCEL` after a cancel are pushed to
  PES 2017 as to PES 2014 to 2016 and 2018 to 2021.

Client checklist (one client, Quick Match, no opponent):
1. Search. Log must show `CMD_START_MATCHING` then the `SEARCHING` push.
2. Cancel > Yes. Expect `CMD_CANCEL_MATCHING` NOERR, then the `CANCEL` push,
   and the screen returns to Matchmaking Settings within seconds. Returns:
   confirmed. Stays on "Searching": the push is not what the cancel waits
   for; note any request sent after it (a `CMD_LEAVE_ROOM` would mean the
   status was not 1).
3. If no `CMD_CANCEL_MATCHING` is sent at all, the cancel is local to the
   client; the server then only learns by the idle limit, and the reservation
   must not block the next search (search again at once).
4. Search again after the cancel: it must start normally.

### Online competitions

- READ: every competition reply passes `retain_read` for PES 2017, so no key
  the client has no name for is sent. A unit test now holds each builder
  (list, details, tournament, playoff pairing, team data, qualifying table,
  and the player-count, round, match-end, qualifying-end and end pushes) to
  the text and nested types `decoder-types.txt` lists for its decoder:
  no mismatch found.
- Still unread: how the playoff screens treat a tie with a winner
  (`CMD_GET_COMPLG_PLAYOFF_RESULTS`, `..._TOURNAMENT` with `home_score` and
  `win_pid` set), `CMD_GET_COMPLG_COMMENDATION_DATA` (answered with `result`
  only) and the goal and assist rankings.

Client checklist (two clients, a 2-player `[[competitions]]` cup):
1. Play the qualifying matches to a result with a winner (one goal). Then
   Qualifying Round Data > Current Match Results shows Win and Loss.
2. After the third qualifier, the playoff: both clients must get
   `CMD_WATCH_COMPLG_END` `FINAL_ADVANCEMENT`, open the bracket
   (`CMD_GET_COMPLG_TOURNAMENT`) and "To Next Match" must pair them again.
   A client that exits here: read its CODE and look up the number in the
   decoder named by the last request.
3. After the final: the winner's client must show the champion screen
   (`CMD_WATCH_COMPLG_END` `END_PLAYOFF`), the other the exit one.

## Cups: the closing screens, withdrawing, a finished cup across a restart (2026-10-30)

Labels: **READ** is the client's code, **BUILT** is covered by the tests named,
**CHOSEN** is a value the client does not fix. No client was run.

### PES 2013: a final decided on the pitch, the loser's screens, title holders

- READ: after the final's `CMD_WATCH_COMPLG_END_MATCH` and
  `CMD_WATCH_COMPLG_END` (`END_PLAYOFF`) both finalists ask for the same
  closing replies. Their key tables are in `pes2013_compe_views.rs`:
  `CMD_GET_COMPLG_PLAYOFF_RESULTS` (`my_result` from enum 0x16: `VICTORY` for
  the champion, `SECOND_PLACE` for the loser), `CMD_GET_COMPLG_MYRESULTS`,
  `CMD_GET_COMPLG_TOURNAMENT`, `CMD_GET_COMPLG_COMMENDATION_DATA` (the scene
  `0x682280` compares the reply's `pid` with the player's own, so the loser
  gets the champion's record) and `CMD_GET_COMPLG_TITLEHOLDER` (scene
  `0x610cf0`: one to 79 entries or dialog `0x20f0040`).
- READ: outside Master League a row's `team_name` is taken from the client's own
  data by `team_id` (`0x5ad490`) and must not be empty; the reply's `name` and
  `team_name` are therefore always filled from the entrant's team.
- BUILT: `tests/pes2013_compe.rs` `two_players_enter_a_cup_play_it_and_hear_the_result`
  plays the final to a goal, then asks each finalist for these replies, then
  repeats them on a World restarted with only the finished cup storage keeps.
  The row names and the title holder entry are checked non-empty.
- Not a server matter: the penalty shoot-out that "never scores from the pads"
  (2026-10-06) is the driver's input, not a reply. A final decided by a shoot-out
  reports `is_pk` TRUE with the winner in `win_pid` (PES 2012 observed, PES 2013
  built); the final that went 0-0 there was ended by a withdrawal.

Client checklist (two clients, PES 2013):

1. Play the final to a goal in normal time. Winner: commendation, nickname,
   cup home "Winner". Loser: the end screen reads for `SECOND_PLACE` and Competition Results lists both
   finalists by name and team. A generic error dialog (`0x20f000c`) means the
   commendation reply did not parse for the loser.
2. Open the title holders list from the cup menu: one row, champion and team
   named. Dialog `0x20f0040` means the list was empty or over 79.
3. Restart the server and open the title holders again: the row remains.

### PES 2012: withdrawing, other cups, a restart

- READ (xref of the string in `pes2012.exe`): `CMD_LEAVE_COMPLG` is the only
  withdraw the client builds (sender `0x5afc70`, no fields). `CMD_QUIT_COMPLG` is
  in the name tables only; no code pushes it. The reply is read for `result`
  alone. BUILT: `tests/pes2010_2012_community.rs` (leave) and
  `tests/pes2013_compe.rs` (a second leave is refused).
- BUILT: a finished cup is stored (`finished_competitions`, newest 79 kept,
  `pes-storage-sqlite/tests/finished_competitions.rs`) and restored into the
  World. `tests/legacy_compe_knockout.rs` now plays PES 2011's and PES 2012's
  eight-player cups to the champion, asks the loser for the playoff results
  (`SECOND_PLACE`), and serves the title holders from a World that has only
  restored the finished record. The note "finished cups are kept in memory
  only" in `STATUS.md` was out of date.
- Other cups: the cup kind enum has 80 entries (`KONAMI_CHAMPIONSHIP`,
  `KONAMI_CUP_ONLINE`, `D1_Cup` to `D5_Cup`, the `ML_` kinds and 54 reserved
  names). The server lists the cups the panel creates; the kind a panel cup
  carries is the operator's choice.

Client checklist (PES 2012):

1. DONE (OBSERVED 2026-10-31): enter a cup, then the cup menu's last tile "To
   Competition Menu" and Yes at "Take a break from the Qualifying Round": the client sends
   `CMD_LEAVE_COMPLG`, NOERR, and the cup's details read 0/4 users afterwards. That tile is the
   withdraw; the menu has no other.
2. DONE (OBSERVED 2026-10-31): finish a cup, restart the server, open the top menu's Latest
   Competition Results: the cup and its winner remain. The date used to read the restart's day
   and now reads the cup's own (`active_at`).

### PES 2012: Create New Topic after the black list fix

READ again (`bl1.c` to `bl4.c`, scene `0x6205d0`): state 1 sends
`CMD_GET_BLACKLIST`, state 2 waits for the reply to that handle's `rqid`
(`0x5297f0`). When it arrives, a `result` that is not NOERR still advances the
scene (state `0x1869e`); only a missing reply holds it. So the observed spinner
could only be a reply under the wrong `rqid`, which the fix removes
(`bridge::answered_by_newest`, tests `tests/bridge.rs`). The reply's `list_num`
and `blist[i].pid`/`name` match the parser at `0x5304c0`.

Client checklist: Community Board > Create New Topic > Next. The topic opens
without Escape. If it spins again, the log shows which `rqid` the black list
reply carried; a value other than the request's means the correlation is still
stale, and anything else means the scene waits on a later request.

### PES 2011: national and classic teams in the team chooser

READ: the usable list is read at `0x513680` into the session object
(`[0x162e400] + 0x54` count, `+0x7c` array, at most 400 entries). The server
sends 370 ids from the install's database, and every id of all 43 tables in
that file is in it (checked 2026-10-30; the one id only another table has, 3040,
is kept). The file does not label its tables, so which ids are nationals or classics is
INFERRED (low ids, and the tables over 1796 to 1813 and 3000 to 3045). Whatever
the client's chooser offers from its database is inside the list, so the list
cannot refuse a hand pick. The consumer of the list in the chooser is
not located, so that the chooser draws from it stays INFERRED.

Client checklist: Ranking Match, Select Team, pick a national, a classic and a
club by hand. Start Match without "An error has occurred." proves the list is
accepted; the log's `CMD_SET_GAMETEAM` ids must be the picked ones.

OBSERVED 2026-10-31 (two retail clients, Ranking Match 1 vs 1): the chooser is
a ring of 13 entries moved with Left and Right (Down and Up do nothing; the
60 second timer draws a team when it runs out, as seen before). Entries 1 to 9
are clubs (English, Ligue 1, Calcio, Eredivisie, Spanish, PES League, D2
League, Other European, Other Latin American) and 10 to 13 are national
regions (Europe, Africa, the Americas, Asia-Oceania), each opening a list that
Left and Right also move. A hand-picked club (North London) and a hand-picked
national (Australia) each reached Start Match and a played match with no error.
Each client sent one `CMD_SET_GAMETEAM` carrying both sides: `home_team_id`
1059 (North London) with `away_team_id` 101 (a drawn Guinea), and `home_team_id`
1528 (a drawn Valenciennes) with `away_team_id` 57 (the picked Australia). Both
ids are in the 370 sent. No classic team was found: the ring has no classic
entry, and the Europe and Other European lists were read only part of the way.
INFERRED: the classic ids (1796 to 1813, 3000 to 3045) are not offered in the
online chooser. The server answers `CMD_SET_GAMETEAM` NOERR without reading the
ids, so a classic id could not be refused by it either way.


### PES 2013 cup final on two clients (OBSERVED 2026-10-30)

OBSERVED 2026-10-30, two clients, Two-Player Cup, fresh build of main: the final went to a penalty shoot-out and the pads scored (1-0 after the first kicks; a kick scored with the stick held toward a corner and B held, the earlier 'never scores' was the driver's input). Winner: commendation, nickname, cup home Winner, rank 1, Competition Results 'Your Stats: Winner'. Loser: rank 2, Runner-up, Competition Results 'Your Stats: Runner-up', no error dialog. The finished cup is in `finished_competitions` after a server restart. Not seen: a final decided by a goal in normal time (0-0 reached penalties), the title holders list (its menu entry is not located), its content after a restart.
