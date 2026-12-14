# PES 2015 and PES 2016

Grades: OBSERVED (seen on a retail client or in this server's log), CHOSEN
(this project's pick, nothing establishes Konami's), INFERRED.

The numbered sections below are dated session logs, in the order the work
was done; an earlier entry can be superseded by a later one.

## Client

OBSERVED, 2026-10-24: `PES2015.exe` and `PES2016.exe`, 32-bit, version
1.01.00.

## Name lookups, in order

OBSERVED. Each client resolves:

| Step | PES 2015 | PES 2016 |
|---|---|---|
| STUN, at boot | `pes15pcstun.winning-eleven.net` | `pes16pcstun.winning-eleven.net` |
| GateInfo, HTTP port 80 | `ntl.konamionline.com` | `ntl.konamionline.com` |
| Gate, TCP 15800 | `pes15-pc-gate.winning-eleven.net` | `pes16-pc-gate.winning-eleven.net` |

- With no STUN answer the client shows "Please make sure your network settings
  are configured correctly." on entering any online mode.
- GateInfo is `POST /ntl/api/GateInfo.php` with `title_code` `PES2015` or
  `PES2016`, `locale` `US`, `version` `1.01.00`. This server answers 501 today
  and the client proceeds anyway.
- 15800 is the client's own default. When the gate name did not resolve the
  client used 255.255.255.255:15800 from the same call site.

## First gate frame

OBSERVED. Packet 0x0060 (TEXT_COMMAND), body 128 bytes. It passes PES 2014's
frame digest and decrypts with the same cipher (PES 2013's frame, XOR key and
Blowfish key). Decrypted: an 8-byte inner header `00000073 00000073` and a
MessagePack map, padded:

    msgid CMD_GET_SVRLIST, rqid 2 (PES 2016: 1), svrtype GATE,
    client NETCLIENT, timeout 0, lang US, patch_version 1.01.00,
    dlc_version 1.00 (PES 2016: 0.00)

Decrypted hex, PES 2015:

    00000073000000730088a56d73676964af434d445f4745545f5356524c495354a47271696402a773767274797065a447415445a6636c69656e74a94e4554434c49454e54a774696d656f757400a46c616e67a25553ad70617463685f76657273696f6ea7312e30312e3030ab646c635f76657273696f6ea4312e30304e7b9501

So the frame and keys are PES 2014's and the body is MessagePack, which
PES 2017 to PES 2021 use, where PES 2014 uses JSON.

## What the server does

- BUILT: `Title::Pes2015` and `Title::Pes2016`, gate port 15800, support level
  `Verified` (two retail clients each, 2026-10-24); `BodyFormat::of` returns MessagePack for both.
- CHOSEN: the gate session keeps PES 2014's shape (one chain on every role
  the server list advertises, the 2014 version reply). Every command after it
  is answered by PES 2017's handlers (`Title::chain_title`), because the
  images' vocabulary is PES 2017's (below).
- Tests: `crates/pes-era-keyvalue/tests/pes2015_body.rs` decodes the hex above
  and round-trips the gate's server list reply.
- A decrypted body that fails to decode is logged at DEBUG (first 256 bytes,
  hex) as "undecodable body, decrypted".

## Client configuration

`pes-dnshook.toml` beside the executable. Replace the ports with the server's
HTTP port and gate port; the other roles are advertised in the server list.

    [[server]]
    hosts = [
        "pes15pcstun.winning-eleven.net",
        "pes15-pc-gate.winning-eleven.net",
        "ntl.konamionline.com",
        "info.service.konamionline.com",
    ]
    to = "<server address>"
    ports = { 80 = <server http port>, 15800 = <gate port> }
    exe = ["PES2015.exe"]

PES 2016 is the same with `pes16pcstun`, `pes16-pc-gate` and
`exe = ["PES2016.exe"]`. Both dial 15800, and one server listener serves them
both (`docs/networking.md`, "One gate port for several titles"): the first
request names the data pack (1.00 for PES 2015, 0.00 for PES 2016) and the
`GateInfo.php` post names `PES2015` or `PES2016`.

Server side, one entry per title, the same gate port in both:

    [[titles]]
    title = "pes2015"
    ports = { gate = 15800, account = 15801, menu = 15802, chat = 15803 }
    serve_server_list = true
    gate_default = true

    [[titles]]
    title = "pes2016"
    ports = { gate = 15800, account = 15811, menu = 15812, chat = 15813 }
    serve_server_list = true

## Vocabulary

OBSERVED (static), from the string pools of `PES2015.exe` (238 `CMD_*` names)
and `PES2016.exe` (274): `corpus/pes2015/reference/command-names.txt`,
`corpus/pes2016/reference/command-names.txt`, `vocabulary-diff.txt`.

- All but seven of PES 2015's names are in PES 2017's (the seven:
  `CMD_COMPLETE_MATCH_MENU`, `CMD_UPDATE_MATCH_MENU`,
  `CMD_GET_MYCLUB_ACHIEVEMENT_BONUS`, `CMD_GET_MYCLUB_GAMEPLAYER_RATE`,
  `CMD_SET_MYCLUB_GAMEPLAYER_CONCEPT`, `CMD_SEND_MATCHING_CHECK_RES`,
  `CMD_SEND_NETWORK_QUALITY`). PES 2016 adds compev, myClub staff and cloud
  squad, and `CMD_GET_URGENT_ANNOUNCEMENT`.
- 148 of PES 2014's names are absent: Master League Online (`*_ML_*`),
  `CMD_GET_KONAMIID`, `CMD_SET_KONAMIID`, `CMD_GET_ML_GAMEPLAN`, the old
  session and widget commands. 89 are new against PES 2014: myClub, the Steam
  login and store, divisions, `CMD_GET_GP_ACHIEVEMENT` and
  `CMD_SET_GP_ACHIEVEMENT`.
- The URL kinds are PES 2017's (`url-kinds.txt`), plus PES 2014's older ones.

## Observed session, PES 2015, 2026-10-24

OBSERVED against the first build:

1. Gate: `CMD_GET_SVRLIST`, `CMD_GET_URLLIST`, `CMD_GET_SVRVERSION`,
   `CMD_GET_SVRTIME`, `CMD_DISCONNECT` (MOV), all `NOERR`; the client shows
   "There are currently no updates via Live Update."
2. Terms (`/eula/pes`) shown and agreed. The client shows the document as
   plain text: the HTML's closing `</p>` appeared literally. The url list now
   puts the `EULA_*` kinds under `/pes2015/eula/`, which the asset service
   answers as stripped plain text.
3. With PES 2014's url list the client stayed on "Establishing
   communications" and sent only heartbeats on the account connection. The
   image holds `AUTH_STEAM` and `CMD_AUTH_STEAM`; with an `AUTH_STEAM` url
   the client posts `/auth/steam` (`msgid`, `rqid`, `urltype`, `ticket`,
   `steamid`), then `CMD_GET_CHALLENGECODE`, `CMD_LOGIN`,
   `CMD_GET_PLAYERLIST` (empty, so "Create User Data"), `CMD_CREATE_PLAYER`,
   `CMD_SET_LANGUAGE`, `CMD_GET_PLAYERLIST`, `CMD_DISCONNECT`, `CMD_LOGIN`,
   `CMD_SET_CURRENTPLAYER`, `CMD_GET_PLAYERINFO`, `CMD_GET_GP_ACHIEVEMENT`.
4. `CMD_GET_GP_ACHIEVEMENT` answered `ERR_REFUSED` (PES 2014's settings list
   has no such command) and the client showed "An unexpected problem has
   occurred while communicating with the PES2015 server." with no code.

Against PES 2017's handlers (OBSERVED, 2026-10-24, the same client):

5. `CMD_GET_GP_ACHIEVEMENT` and `CMD_SET_GP_ACHIEVEMENT` answered, then the PC
   specification survey, `CMD_SEND_IPANDPORT_NTL`, `CMD_GET_GAME_TEAM_LIST`,
   `CMD_GET_SERVER_ENV`, `CMD_GET_GAMERELAY_QUALITYCHECKLIST`,
   `CMD_GET_MANNER_WARN`, `CMD_GET_PRIVATEINFOTITLELIST`,
   `CMD_GET_DMM_NOTIFICATION` and an `AVATAR` fetch: the online main menu
   (`Log in to PES2015 Server` replaced by the player's GP and level bar).
6. Entering an online mode: `CMD_GET_STORE_PRODUCT_LIST`,
   `CMD_GET_STORE_TRANSACTION_STATE`, `CMD_JOIN_ONLINE_MODE`, then the mode's
   own commands.
7. Friendly Match Lobby: `CMD_GET_LOBBYLIST` (Lobby 1 to 4),
   `CMD_JOIN_LOBBY`, `CMD_GET_LOBBYINFO`, `CMD_GET_BLOCKLIST` (Block 1),
   `CMD_JOIN_BLOCK`, `CMD_REQWATCHL_ROOMLIST` (Match Room List). Set up Match
   Room: `CMD_CREATEJOIN_ROOM`, `CMD_SET_GAMEENV`, the owner in its room
   ("Please wait for your opponent to select [Start Match]."). Leave Match
   Room: `CMD_LEAVE_ROOM`, back to the room list.
8. Online Divisions: `CMD_GET_DIVISION_INFO` shows Division 12 with its
   promotion and relegation lines; To Next Match, a team, Matchmaking
   Settings (`CMD_GET_QUICKMATCHOPTION`), Go to Matchmaking
   (`CMD_GET_MAINTENANCE_INFO`, `CMD_GET_GAME_TEAM_LIST`,
   `CMD_START_MATCHING`): "Searching for an Opponent."
9. Cancel > Yes sends `CMD_CANCEL_MATCHING`; with no `CANCEL` on the
   matching watch the client stays searching. With the `SEARCHING` push after
   the start and `CANCEL` after the cancel, as PES 2014 and PES 2018 take
   them, it returns to Matchmaking Settings.

Two clients, two Steam accounts (`steam_id` in the hook config, which
answers the game's flat `SteamUser()` accessor), Quick Match (OBSERVED,
2026-10-24):

10. `CMD_START_MATCHING` from each, `SEARCHING` to each, then the pairing
    push. With `FINISH` (PES 2017's) both clients showed one name and kept
    searching. With `FOUND` (PES 2014's) both showed "Checking Connection
    Status." and sent `CMD_SEND_MATCHING_CHECK_RES` (`is_passed` YES,
    `pid`, `vs_pid` the opponent), which PES 2017's handlers do not know;
    refused, both showed the generic communication error.
11. Acknowledged, and followed by the `FINISH` push as for PES 2014: both
    sent `CMD_GET_GAMERELAY`, `CMD_SEND_SYSTEM_NOTICE`,
    `CMD_SET_GAMERELAY_CHECK_RES`, `CMD_SET_GAMEMEMBER`,
    `CMD_SET_GAMEMEMBERENV`, `CMD_SET_GAMETEAM`, `CMD_GET_MATCHID`, showed
    the Match Menu with both teams and a countdown, and on Kick-Off
    (`CMD_CHANGE_GAMEPHASE`) played the same match.
12. The match ran to full time on both: `CMD_CHANGE_GAMEPHASE` `1ST`,
    `1ST_15MIN`, `1ST_30MIN`, `BREAK1`, `2ND`, `2ND_15MIN`, `2ND_30MIN`
    with the same `gtimer` from both clients, then
    `CMD_SET_GAMEPLAYER_PLAYTIME` (each side's players, `play_time` 90),
    `CMD_SET_GP_ACHIEVEMENT` and `END` (`gtimer` 31322), 0 - 0. A Quick
    Match is 10 minutes; under two clients on one host the clock ran at about
    5 game minutes per real minute.
13. No key was pressed after full time. Three minutes later one client sent
    `CMD_SEND_ABNORMALEND` (`reason` `DEGRADE_P2P`) and showed "This match
    will be abandoned due to unforeseen circumstances."; the other showed
    "Connection quality with pesfive has significantly worsened. Canceling
    match." Whether the clients wait for a server push after `END` or for a
    key on the stats screen is open: PES 2014's clients left the stats on a
    key and then sent `CMD_GET_MATCHID` and `CMD_LEAVE_ROOM`.

So the pairing half of the session is PES 2014's (`FOUND`, the connection
check, `FINISH`) while everything around it is PES 2017's. The handlers are
PES 2017's (`Title::chain_title`) and the World renderer decides the pushes
a client waits on by the wire title (`Pes2021World::for_wire`).

## Room match, PES 2015, two clients (OBSERVED, 2026-10-24)

1. pesfive sets up a 5 minute room; pessix opens it from the room list and
   presses Enter: no "Data Pack Incompatible." (room `dlcontent` "1.00", this
   client's login version). Unlike PES 2016, the match then starts by itself:
   team selection, the Match Menu, Kick-Off on both.
2. Full time on both with the same Team Stats (0 - 0). The server pushes
   `CMD_WATCH_GAMEADDPOINT` to both and the room goes `WAITING`. Confirm shows a
   Results menu (Next, Match Details, Highlights).
3. Next sends `CMD_SEND_STATS_DATA` and `CMD_SEND_NETWORK_QUALITY` (with
   `network_quality`, `base_network_quality`, `is_quality_check_failed`, ...)
   from each. Refused, both clients showed "An unexpected problem has occurred
   while communicating with the PES2015 server." The command is PES 2015's
   alone of this chain (READ, `command-names.txt`); acknowledged, both send
   `CMD_LEAVE_GAME` and return to the room: "[001]Room pesfive", pesfive v
   pessix, "1 Match(es)", "You can now start the match by selecting Start
   Match.".

## Observed session, PES 2016, 2026-10-24

Two retail PES 2016 clients (accounts pesfive and pessix) on two Steam ids:
the name-lookup hook reports the id from `SteamEncryptedAppTicket_GetTicketSteamID`
as well as the user accessor (commit 266a397f), which this build asks for.

1. Both log in with `dlc_version` "0.00" in `CMD_LOGIN` and `CMD_CHECK_CHEAT`
   (OBSERVED; PES 2015 sends "1.00").
2. pesfive creates a Friendly Match Lobby room. pessix sees it in the room
   list and opens it (Match Room Details; `CMD_REQWATCHL_ROOMPLAYERLIST_NTL`
   answered).
3. pessix presses Enter and gets "Data Pack Incompatible." The client sends
   nothing to the server afterwards except `CMD_GET_MAINTENANCE_INFO`
   (OBSERVED), so the refusal is a local comparison against data already
   received.

The same dialog appeared on PES 2014 and was cleared by a `dlcontent` in the
room entry equal to the client's own data pack version. The server's player
card does not carry `dlcontent` in PES 2017's shape
(`playerinfo::write_player_info_2017`), so the room entry is the only
candidate this server sends. PES2016.exe holds `dlcontent` once, in the string
pool shared by the player-info and room decoders (READ); what the value is
compared with was not traced, so the cause is INFERRED.

Room entries for wire title PES 2016 carry `dlcontent` "0.00" (the client's
own login version), and for PES 2015 "1.00" (`pes2021_rooms::room_dlcontent`).
PES 2017 and PES 2021 are unchanged.

4. With that (OBSERVED, 2026-10-24): pessix's Enter joins the room with no
   dialog (`CMD_ENTRY_GAME`, `CMD_WATCH_ENTRY_GAME` and the room player list to
   both); both clients show HOME pesfive and AWAY pessix and "You can now start
   the match by selecting Start Match."
5. Start Match on both: `CMD_SET_GAMEMEMBER`, `CMD_WATCH_ROOMSTATE`,
   `CMD_SET_GAMEMEMBERENV`, the shared team selection (a countdown, HOME and
   AWAY), the Online Match menu, Kick-Off (`CMD_SEND_MATCH_TEAM_INFO`,
   `CMD_CHANGE_GAMEPHASE`) and the same 5 minute match on both
  .
6. Full time on both: `END`, `CMD_SET_GAMEPLAYER_PLAYTIME`, "Time Up" with the
   same Player Rankings on both (0 - 0). Confirm on the stats screen sends
   `CMD_SEND_STATS_DATA` and `CMD_SEND_GAME_RESULT` (`gameend_reason`
   NORMAL_END, `home_score`, `away_score`, team ids, network counters) from
   each; the server answers `CMD_WATCH_GAMEADDPOINT` (NORMAL_END, both
   players, `oldrating` 500) to both, and the clients return to the room with
   "1 Match(es)". So the PES 2015 abandon after full time (step 13 above) came
   from the stats screen being left untouched, INFERRED.
7. After the result both clients read the room list (`CMD_REQWATCHL_ROOMLIST`)
   to fill the room screen's header from their own room's entry. The World
   hides a room whose match is under way from every key-value player's list,
   and the exception that keeps a member's own room in it named PES 2017 and
   later only, so the reply was `DEL` for room 1 and an empty `ADD`. Both
   clients stayed in the room and showed the unfilled "[%d]%s" header, no
   players and the owner's settings greyed (OBSERVED). The room itself was
   never deleted in the World. Wire titles PES 2015 and PES 2016 now have the
   exception (`World::reads_own_room_from_list`; PES 2016 is the observed
   case, PES 2015 shares its handlers and is INFERRED). OBSERVED 2026-10-24 on two
   retail PES 2016 clients: after Confirm both are back in "[001]Room pesfive"
   with HOME pesfive, AWAY pessix and "1 Match(es)". The room is not
   deleted in the World; step 8 covers how it returns to waiting.
8. The post-match requests, in order, were `CMD_CHANGE_GAMEPHASE` END,
   `CMD_SET_GAMEPLAYER_PLAYTIME`, `CMD_SEND_STATS_DATA`, `CMD_SEND_GAME_RESULT`,
   `CMD_REQWATCHL_ROOMLIST` and `CMD_LEAVE_GAME` (OBSERVED, both clients). There
   was no `CMD_GET_ENTRY_GAME`, so the room stayed `RESULTWAIT` and Start Match
   showed "Please wait for all users to return to the Main Menu." and stayed.
   For wire titles PES 2015 and PES 2016 `CMD_LEAVE_GAME` now counts as the
   player's return to the room (`World::returned_to_room`), and the room
   waits again on the next tick after both have left.
9. With that (OBSERVED, 2026-10-24, the same two clients): after the second
   match's Time Up, Confirm shows a Results menu (Next, Match Details,
   Highlights; "Next 0/2"); Next on both sends `CMD_LEAVE_GAME` and, with no
   further key, both go to the next match's team selection
   (`CMD_CHANGE_GAMEPHASE`, `CMD_SET_GAMEMEMBERENV`) and play it from the same
   room.

Quick Match, the same two clients (OBSERVED, 2026-10-24):

10. `CMD_START_MATCHING` from each and `SEARCHING` to each. With PES 2014's
    `FOUND` (as PES 2015 takes it) both stayed on "Searching for an
    Opponent." PES 2016's image has PES 2017's `CMD_SEND_MATCHING_RESULT`
    and not PES 2015's `CMD_SEND_MATCHING_CHECK_RES` (READ,
    `corpus/pes2016/reference/command-names.txt`), so its pairing push is PES
    2017's `FINISH`. With it both sent `CMD_GET_GAMERELAY`,
    `CMD_SEND_SYSTEM_NOTICE`, `CMD_SET_GAMERELAY_CHECK_RES`,
    `CMD_SEND_MATCHING_RESULT`, `CMD_SET_GAMEMEMBER`, `CMD_SET_GAMEMEMBERENV`,
    `CMD_SET_GAMETEAM`, `CMD_GET_MATCHID`, showed the Online Match menu and
    played the 10 minute match on both.
11. Full time on both (0 - 0, the same Player Rankings); Confirm sent
    `CMD_SEND_STATS_DATA` and `CMD_SEND_GAME_RESULT` from each, the server
    pushed `CMD_WATCH_GAMEADDPOINT` (NORMAL_END) to both, and each sent
    `CMD_LEAVE_ROOM` and returned to Matchmaking Settings.
12. Cancel while searching: `CMD_CANCEL_MATCHING`, the `CANCEL` push, back to
    Matchmaking Settings on both.

PES 2015 Quick Match at full time (OBSERVED, 2026-10-24, two retail clients,
twice):

13. Both sent `CMD_SET_GAMEPLAYER_PLAYTIME` and `CMD_CHANGE_GAMEPHASE` `END`;
    the server pushed nothing. One client showed the Time Up player rankings
    and the other a blank stadium. Without Confirm, about three minutes later
    one client sent `CMD_SEND_ABNORMALEND` with reason `DEGRADE_P2P` and showed
    "This match will be abandoned due to unforeseen circumstances."; the other
    showed "Connection quality with pesfive has significantly worsened.
    Canceling match." With a key pressed the abandon came after about 40 s.
    PES 2015 sends no `CMD_SEND_GAME_RESULT` in either mode; its room match
    got `CMD_WATCH_GAMEADDPOINT` straight after `END`.
14. Cause (INFERRED from the World's code path; the retail rerun settles it):
    a Quick Match player is seated in the paired room by
    `CMD_SEND_MATCHING_RESULT`, which PES 2017 and PES 2016 send and PES 2015
    does not (it ends the pairing with `CMD_SEND_MATCHING_CHECK_RES`, as PES
    2014 does). A room match's players are seated by joining. An unseated
    player's match reports (`CMD_CHANGE_GAMEPHASE` and the rest) found no
    room and were refused with no wire answer, so no result was ever built.
    Fix as built (verified in item 15): for wire title PES 2015 the connection
    check seats the player (`Command::AcceptQuickMatch`), and the first `END`
    to arrive pushes `CMD_WATCH_GAMEADDPOINT` to both clients, as in the room
    match. PES 2014 sends the same check and no
    `CMD_SEND_MATCHING_RESULT`, but its result push is the PES 2013 form and
    its full time was never watched for a push, so it is left as it was.
15. Verified (OBSERVED, 2026-10-24, two retail clients): with the check
    seating the player, the first `END` pushed `CMD_WATCH_GAMEADDPOINT` to
    both, both showed the Results menu with no abandon, and Next sent
    `CMD_SEND_STATS_DATA`, `CMD_SEND_NETWORK_QUALITY` and `CMD_LEAVE_ROOM` and
    returned both to Matchmaking Settings
   .

## Rankings and friends (BUILT 2026-10-24; PES 2016 board OBSERVED)

OBSERVED (2026-10-24, two PES 2016 clients, 5084dbd9): with one profile per
title, an Online Divisions match (its `CMD_START_MATCHING` carries an empty
`matching_type`, so it is stored ranked; Quick Match and lobby rooms are not)
ended with "Changes in rating" 500 > 500 for both and game 1 on the Division
12 table. Online Divisions > Ranking > Overall Rankings then fetched
`/pes2016/ranking/RANK` (`rows=2`) and listed pessix and pesfive at 500, the
user card showing Division 12, 1 match, 0/1/0. Extras > Statistics > Overall
Ranked Match Rankings fetches the same board; before the profile split it
answered `rows=0` ("Unable to find any ranked users."). PES 2015, the same
two accounts on their own PES 2015 profiles (OBSERVED, 2026-10-24): an Online
Divisions match gives "Changes in rating" 500 > 500 on both, game 1 on the
Division 12 table and 60 EXGP, and Online Divisions > Ranking > Overall
Rankings lists both at 500 (`rows=2`).

READ from the retail images (string pools, both titles alike):

- Rankings. The images hold `CmdGetRanking`, `CmdGetRankingByidClient`,
  `CmdGetDivisionRanking` and `CmdGetDivisionRankingByidClient` (HTTP codecs,
  kinds `RANK`, `RANK_BYID`, `DIVISION_RANK`, `DIVISION_RANK_BYID`) and the
  menu classes `OnlineRanking`, `OnlineSeasonSelectDivisionRanking`,
  `RankingLeague` and `RankingTeam`. The reply keys are PES 2017's: `result`,
  `date`, `total_rank_num`, `rank_list` of `rank`, `point` and `user` (`pid`,
  `name`, `xuid`, `xuid_one`, `division`, `favoriteTeam`, `favoritePlayer`,
  `intro`, `manner`, `match_record` of `win_count`, `draw_count`, `lose_count`,
  `win_s_max`, `rating`). The request keys are `urltype`, `start_index` and
  `division` (and `pid`, `xuid`, `xuid_one` for the by-id kinds). So the boards
  are PES 2017's (`pes-service-gate/src/rankings.rs`, JSON dialect).
- Fixed: both titles were handed their board urls under PES 2017's prefix,
  which scopes a board to PES 2017's players, so a PES 2015 or PES 2016 board
  would have listed nobody. The four player kinds now sit under `/pes2015` and
  `/pes2016` (`gateinfo::pes2015_urls`, `pes2016_urls`); each board lists its
  own title's players (the title tag is the wire title, `Title::as_str`).
  Everything else of the url list is unchanged. Test:
  `each_title_has_its_own_player_board_prefix` and
  `pes2018_ranking_is_json_and_scoped_to_its_own_players`.
- Friends and mail: no `CMD_*FRIEND*`, `CMD_*FOLLOW*`, `CMD_*MAIL*` or
  `CMD_*BLACKLIST*` name in either image (`corpus/pes2015/reference/command-names.txt`,
  `corpus/pes2016/reference/command-names.txt`), and PES 2017 has none either. The
  game has no such feature, so the README cell is "not in the game".

Checks for a retail client, single client first (INFERRED menu paths: the
screen names come from the class names above and PES 2017's layout; the
server logs `ranking board requested` with the board and row count when the
client asks, which settles whether a path was the right one):

0. Which matches store ranked stats (READ in `pes-world/src/world.rs` and
   `pes2021_world.rs`): a match from a Quick Match pairing is stored ranked
   unless its `CMD_START_MATCHING` carries `matching_type` `OC_QUICK`; a room
   match from the Friendly Match Lobby is never ranked. OBSERVED 2026-10-24:
   after Friendly Match Lobby and Quick Match matches every profile had
   played 0, so the Quick Match of these two titles sends `OC_QUICK`
   (unranked). INFERRED: Home > Online Divisions (PES 2015: "Searching for an
   Opponent") sends another type and is the ranked mode; the server now logs
   `matching started wire=... matching_type=...`, which settles it. Play a
   division match on both clients first, then open the board.
1. After two clients have played a ranked match (Online Divisions) to a result (the
   player is tagged on login, the result is stored): on one client Extras >
   Rankings (or the Online entry of Extras). Expected: an Overall ranking board
   listing both players with Division, Matches, W/D/L and Rating. A board
   that shows "No Data" with `ranking board requested ... rows=0` in the
   server log means the players are not tagged for the title; one with no log
   line means the path was not the one that fetches it.
2. Home > Online Divisions, then the division table's ranking view
   (`OnlineSeasonSelectDivisionRanking`): the division's players with ranks.
3. A client that exits or shows an error as the board loads would mean a key
   the decoder reads strictly is missing; capture the request and report the
   error code.

Profile ids (CHOSEN, 2026-10-24): PES 2015 and PES 2016 run PES 2017's
handlers, and keyed on that chain title one Steam account was one profile
(`account::title_pid`) tagged with whichever title it first played, so a
player appeared on one title's board only (OBSERVED: PES 2016's board said
"Unable to find any ranked users." with rows=0 while the same accounts were
tagged `pes2015`). The identity and the World's ids now use the wire title,
with their own salts, so one Steam account is a separate profile on each of
PES 2015 and PES 2016; PES 2014 and 2017 to 2021 ids are unchanged. Profiles
made earlier on those two titles keep the PES 2017 id and are not carried over.
Tests: `the_same_steam_account_is_one_profile_per_wire_title`,
`pes2015_and_pes2016_boards_each_list_their_own_profile`.

## myClub cards from the operator's install (BUILT 2026-10-29; both titles run on a client 2026-10-29)

`[myclub] pes2015_game_dir` / `pes2016_game_dir` name an install; the server
reads it when the title's first client connects and serves nothing from the
repository. The engine is PES 2017's (`pes2017_myclub.rs`, `Gen::Pes2015`,
`Gen::Pes2016`), the data readers `pes-gamedata/src/pes2015.rs` and
`pes2016.rs`, the keys `pes2015.myclub.*` and `pes2016.myclub.*`.

READ from the retail installs (all four files stored plain, no ESYS wrapper;
every assignment's player and team exists, every team names a manager):

| | PES 2015 | PES 2016 |
|---|---|---|
| Base pack | `Data/dt10.cpk` | `Data/dt10_win.cpk` |
| Update pack | `download/dt80_100E.cpk`, the one `DpFileList.bin` lists (the A and U packs are identical; the J pack differs) | none in the install |
| `Player.bin` | 180 bytes: id `+0x00`, printed name `+0x84` | 184 bytes: id `+0x04`, printed name `+0x88` |
| `PlayerAssignment.bin` | 16 bytes: player `+4`, team `+8`, number `+12`, order `+13` | same |
| `Team.bin` | 1,400 bytes: manager id `+0x00`, id `+0x08`, name `+0xea`, short `+0x2ec` | same |
| `Coach.bin` | 108 bytes: id `+0x00`, name `+0x3e` | same |

Abilities, positions and ratings are not decoded for this generation, so
`overall` is CHOSEN (70) and `position` is not sent. The agent tile's `type` is text (PES 2015 `PAY`, PES 2016 `TOP`) and `rarity` a number; see the results below.
Cards, squads, managers, vs COM, the manager market and agents behave as PES
2017's, in each title's own field set: PES 2015 cards carry `overall` and no
`level_info`, its squad one `coach_id`, its main squad one `coach` record and
its manager lists no adaptability columns; PES 2016's cards are PES 2017's;
both tiles carry `name_jp`. `skill`, `type`, `rate` and `rate_table` on an
agent are read by those decoders and are not sent (value types not read).
The scout screens (`CMD_EXTEND_MYCLUB_TEAM_SCOUTMAX`, scout matching rate) are
acknowledged only.

Client check (run on both titles, results below):

1. Set the key, start the server, log in, Home > myClub. A club is created
   (name, region); the Club House lists 18 starter cards with the real
   players' names and a manager from the install, and the GP header shows the
   starting balance.
2. Squad Management shows the 18 cards; Members > Managers lists the manager.
3. Contract > Agent: the Standard Agent tile is listed (not empty). Buy it,
   then use it: a signed player is added, GP drops by the price, the card
   list shows 19.
4. Contract > Hire Manager lists market managers; buying one completes.
5. VS COM reaches kick-off and a result (`CMD_SET_MYCLUB_VSCOM_GAMERESULT`).
6. A decoder error or an exit on any list names the command in the server
   log; the field it needs is then read from the client (the agent `type` and
   `rarity`, and PES 2015's `position`, are the first suspects).

### Result of the PES 2015 run (OBSERVED 2026-10-29, one client)

1. Club creation and the Club House: passed (team, name, five managers from the
   install, the club with 4-2-3-1 and Team Strength 1260).
2. Squad Management and Members: passed (18 players with install names and
   ratings, the manager in Managers List).
3. Contract > Sign Player: Top Agent lists the Standard Agent once `type`
   is sent (READ: `type` is text, `FREE`/`PAY`/`SPECIAL`, and the Top Agent
   list keeps `PAY` and `SPECIAL`; `rarity` is a number). Pay with GP sent
   `CMD_BUY_MYCLUB_MARKET_AGENT` (GP 95,000 to 90,000) and
   `CMD_USE_MYCLUB_AGENT`, whose request carries `agent_list` (ids) and no
   `agent_id`, returned a player. `skill` absent drew "No String" on the
   tile; it is sent now. `rate` is a record (`rate_table` inside), not a
   number.
4. Hire Manager: passed (list, Pay with GP, "You have hired a new manager").
   The `CMD_SET_GP_ACHIEVEMENT` reply carries `all_gp`; with `result` alone
   the client blanked the GP header to 0 after the hire.
5. VS COM: the opponent reply needs `gametime` and `pes_pname` (READ,
   `0x17fad80`). The client then played to full time (3-0) and sent
   `CMD_SET_MYCLUB_VSCOM_GAMERESULT`, answered NOERR. The earlier freezes
   were the goal Replay panel, which waits for START: the main thread sat in
   the engine's wait loop with no network call outstanding.

### Result of the PES 2016 run (OBSERVED 2026-10-29, one client)

Club creation (North London, five managers from the install), a loan
signing, Hire Manager (GP 95,000 to 90,000), Top Agent with `type` `TOP`
(Likelihood of successful deal 100.0% on the white row), Pay with GP (GP
100,000 to 95,000), "New Signing Announced" (A. EIZAGUIRRE; the use request
sends `agent_list` as records with `agent_id`, `count`, `grade`), and VS COM
to full time (4-0) with the result answered NOERR. PES 2016's decoder
(`0x18af290`) reads `type` against `SCOUT`, `TOP`, `SPECIAL`. Not looked at:
the squad count after the signing, and PES 2016's reads of `gametime` and
`pes_pname`.
