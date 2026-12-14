# Titles: what is tested, implemented and limited

One section per title; the README carries the summary table and `STATUS.md` the current state.

Evidence grades: OBSERVED (seen on a retail client or in a stored record), READ
(taken from the client's own code or data), INFERRED (from a decompile or
documentation, no traffic to check it), CHOSEN (a value this project picked
because nothing establishes the original).

## What the status words mean

- **Tested**: a retail game client did this against this server and it was
  observed working.
- **Partly tested**: a retail client got through part of it.
- **Implemented**: covered by tests through a real `World` and SQLite, no retail
  client run.
- **Not in the game**: the client has no commands for it (`docs/coverage.md`).
- **Not implemented**: not built, or only a seam that answers without acting.

The machine-checked claim behind every row is the `Support` enum in
`crates/pes-proto/src/title.rs`. `Verified` is a title whose every applicable
column is tested (PES4, PES5, PES6, PES 2008 to PES 2021); WE9, WE9 LE and
WE2007 are `FramingOnly`, never run on a client. The server prints each title's
caveat at start-up.

## Played over the internet

OBSERVED: two retail clients played a match to full time over the internet against a server in registered auth mode (panel accounts, per-game downloads, TLS front), stored with a Normal result, for PES5, PES6 (lobby room, through the relay), PES 2008 to PES 2021 (PES 2021 through the TURN relay and needing continuous pad input; PES 2018 as a copy playing as the account's linked Steam ID, since the Steam copy faults at start-up). PES4 was played earlier through the seat page. WE9, WE9 LE and WE2007 were not run.

## Online modes per title

| Title | Rooms | Quick match | 2v2/co-op | Communities/clans | Cups/competitions/events | Divisions | Rankings | Friends/mail | Master League/myClub |
|---|---|---|---|---|---|---|---|---|---|
| PES4/WE8 | tested | n/a | n/a | n/a | n/a | n/a | n/a | n/a | n/a |
| PES5 | tested | tested | n/a | n/a | tested | tested | tested | tested | n/a |
| WE9/WE9 LE | built | built | n/a | n/a | built | built | built | built | n/a |
| PES6 | tested | tested | tested | tested | tested | tested | tested | tested | n/a |
| WE2007 | built | built | built | built | built | built | built | built | n/a |
| PES 2008 | tested | tested | n/a | n/a | n/a | tested | tested | n/a | n/a |
| PES 2009 | tested | tested | n/a | n/a | n/a | tested | tested | tested | n/a |
| PES 2010 | tested | tested | tested | n/a | n/a | tested | tested | tested | n/a |
| PES 2011 | tested | tested | tested | tested | partly tested (qualifying match played; knockout and results built) | tested | tested | tested | tested |
| PES 2012 | tested | tested | tested | tested | tested | tested | tested | tested | tested |
| PES 2013 | tested | tested | tested | tested | tested | tested | tested | tested | tested |
| PES 2014 | tested | tested | partly tested (Ranking 2 vs 2 with guests; Team Play to full time with two and three players; short taps only: 2 of 4 matches ended in SYNC_FAILED) | n/a | tested (cup entered, qualifying match played and credited) | n/a | tested | n/a | tested (Master League Online; market of 9,905 players, needs the install named) |
| PES 2015 | tested | tested | tested (guest Quick Match; Team Play with three clients) | n/a | tested | tested | tested | n/a | tested (myClub to a VS COM result) |
| PES 2016 | tested | tested | tested (guest Quick Match; Team Play with three clients) | n/a | tested | tested | tested | n/a | tested (myClub to a VS COM result) |
| PES 2017 | tested | tested | tested | n/a | partly tested (qualifying match; events built) | tested | tested | n/a | tested (VS COM; Manager Info skill fields built) |
| PES 2018 | tested | tested | tested | tested | tested | tested | tested | tested (follows) | tested |
| PES 2019 | tested | tested | tested | tested | tested (events) | tested | tested | tested (follows) | tested (VS COM, Ranked Match, events, markets) |
| PES 2020 | tested | tested | tested | tested | tested (events) | tested | tested | tested (follows) | tested |
| PES 2021 | tested | tested | tested | tested | partly tested (Matchday and a COM event played; final and rewards partly built, Online Tournaments built) | tested | tested | tested (follows) | tested |

Status: tested (a retail client did it), built (automated tests only), missing, n/a (no such mode in the game).
Open gaps per title are in STATUS.md. The grades follow `docs/coverage.md`. "n/a" for communities on PES5 and PES 2009, and cups on PES 2009: their clients send no group (`0x50xx`) or cup request. PES 2013's handlers answer the PES 2010-2012 community, competition and Master League commands whose request matches (built, no client run); see `docs/pes2010-2012-community-ml.md`.

PES 2018 to PES 2020 competitions, events and clans (READ from the images and schemas):

- PES 2018 and PES 2019 have 28 `COMPLG` commands; PES 2020 has no competition league. All three have myClub events (10 to 12 `COMPEV` commands).
- Every `COMPLG`, `COMPEV` and `CLAN` name is answered (`tests/pes2018_2020_competitive_modes.rs`): competitions by PES 2017's entry handler (empty until an operator defines `[[competitions]]`, a seam), events from `[[events]]`.
- OBSERVED menu paths: PES 2018 Competition > ONLINE COMPETITION; PES 2019 Online > What's On; events under myClub (needs an `[[events]]` entry and `[myclub] pes20NN_game_dir`); clans under Online > Online Co-op.
- PES 2018 and PES 2019 competitions, OBSERVED on two clients each: list, entry, team select, "To Next Match" (`matching_type="COMPE"`) paired the clients and a 5 minute match was played to full time through the relay; Rankings listed both. PES 2019 lists cups only when `CMD_GET_EVENT_CATEGORY_LIST` carries the `COMPE` category ("Competition not found." otherwise). OPEN: second and third qualifying match, playoff round.

PES 2014 competition, OBSERVED on two clients: a cup entered and a 5 minute qualifying match played and credited. `matching_type="COMPE"` must be a qualifying search; as a plain quick match nothing is credited. OPEN: second qualifying match, playoff.

## Accounts and the admin panel (all titles)

One shared web panel (`[web]` in `revoserver.toml`, `docs/setup.md`), not a per-title feature: a credential from any title is checked against the same account table. "Implemented" there means covered by tests only. The internet runs above were in registered mode, so the panel-to-game path is OBSERVED for every title played there; a refused login was seen on PES 2008.

- Sign-up: `[web] registration = "open"`, `"invite"` or `"closed"`.
- The account page manages CD keys (one key links to one account; PES 2008 and PES6 downloads carry an issued key instead) and the game-files secret. Each account has a server-generated game password, separate from the website password, for PES6/WE2007 and PES 2013 logins.
- Per-game downloads are a zip with a `tools/dnshook` DLL and config; `/admin/announcements` edits the terms notice, the 2010-2013 greeting and the news list live.
- `[web] public_stats = true` serves public stats (live lobbies, rooms, matches, profiles, standings, leaderboard) as JSON and pages, each title on its own (`docs/admin.md`).
- Also: maintenance mode, timed bans and warnings (`[moderation]`, off by default), login log, match correction, account delete and restore, signup approval, mail, in-game `#` commands (`docs/admin.md`). In-game effect OBSERVED on PES5 (mute, kick, ban, maintenance news) and PES6 (mute, kick, ban, unban); not checked elsewhere.
- Limits: a connection not draining output is closed after 60 s; downloads allow a burst of 24 per address, then one per 5 s; a PES 2013 lobby of 500 players measured about 39 MB (`docs/load-testing.md`).

## PES4 and WE8

Tested: accounts and admin panel, lobby and rooms, chat, peer-to-peer match. Everything else is not in the game.

- No server of its own: clients play peer to peer over UDP (READ, `docs/pes4-network.md`).
- Relay play: the `[pes4]` pairing service pairs two players naming the same code; the lobby is a web panel page. OBSERVED on two retail 1.10 clients: matches to the end, chat, a declined challenge, a restarted joiner.
- Limit: matches are not recorded, the clients report no result.

## PES5, WE9 and WE9 LE

Tested (PES5): login, lobby and rooms, chat, ranked room match, Quick Match (also over the internet), peer-to-peer match, results and stats, friends and blocks, mail, player search, rankings, divisions, admin mute, kick, ban and maintenance news, panel cups, password rooms. Implemented: communities and clans (not in the client), player settings, persistence across restart. WE9 and WE9 LE have not been run.

- WE9 and WE9 LE share the binary and message table (92 ids), on their own ports and lobbies. Layouts are INFERRED, partly READ from `pes5.exe`. `Support::Verified` for PES5; WE9 and WE9 LE `FramingOnly`.
- Mail: PES6's packets with 16-byte sender names, READ.
- Rankings include the promotion forecast and a division list; the cup, goal, assist and player pages are served empty (the client never asks).
- Cups: a panel knockout cup, a tie decided by a room match on two clients.
- Scoring and match rules: Implemented, shared with PES6.

## PES6 and WE2007

Tested: login, accounts and admin panel, lobby and rooms, chat, quick match, peer-to-peer match, results and stats, friends and blocks, mail, rankings, groups, Competition, password rooms, Room Management, player search. A lobby room match through the relay was played to a stored result over the internet. Implemented: player settings, persistence.

- Registration code: PES6's check (`pes6.exe` `0xb48a40`, READ) is PES 2008's family with two differences (`pes_identity::pes6_code_accepted`). The panel issues each account a key it accepts and writes it as the registry `code`, so no CD key is needed; a linked key wins. The login carries `MD5(key || game password)`. OBSERVED: the issued key was accepted and the game reached Lobby 1. WE2007, WE9 and PES5 were not read for this check.
- Mail: `0x4700`/`0x4702`, `0x4780` answered with `0x4782`, `0x4784`, `0x4786`, READ. The bodyless `0x4704` is not sent, its meaning is not read.
- Cups: Implemented (panel knockout cups decided by recorded room matches; a cup decided in game not yet). Competition scheduling: Implemented (`/admin/cups`); OBSERVED: Join list, "Cannot play game until start time.", a cup match in the standings. OPEN: the played and closing phases.
- Competition (Join and Result): Tested (`docs/pes6-competition.md`). Several report commands are not done (`docs/coverage.md`).
- Groups: Tested (create, board, invite, search; leave and panel kick, apply, approve, handover, disband on four clients). The client offers no kick, handover or disband; the web panel does (`/groups`, `/admin/groups`).
- Scoring and match rules (PES5 and PES6): Implemented as options defaulting to the old behaviour (`revoserver.toml`): points rules, Elo from 1000, division by rating, walkout and lag-out arbitration and more. Built, not checked.

## PES 2008

Tested: login, rooms, a room match peer to peer with stored result, quick match, match history, profile, rankings, room chat, room invitations (accepting after Yes partly). Implemented: accounts and admin panel, player settings, persistence. Not in the game: lobby list, friends, communities, mail.

- PES6's frame, key and most records, with some of PES 2009's ids. OBSERVED on two retail clients: login with CD key and password, a room match through extra time with the result shown in Results of last 20 matches, and a Quick Match.
- Ranking boards are a POST to a URL in the gate's web list, answered by this server.
- The hook needs `[[import_table]]` entries. The login carries only the CD key, so the download writes the account's issued token as the registry `code`, which the client accepts (OBSERVED). A CD key links to one PES 2008 account only.
- Match reports, READ: quick match goal `0x6090` (room `0x4375`) is a side byte and a class byte 1 to 5; state `0x6080` is the constant 6; end `0x6110` (room `0x4387`) is one byte.
- Shoot-out, OBSERVED: a two-byte `0x6090` per scored kick (class 5), nothing for a miss, then `0x60d0`, no `0x6110`; the side with more kicks wins. OPEN: home and away wins not both played; room matches not run to a shoot-out (INFERRED same form, not parsed).

## PES 2009

Tested: login, lobby and rooms, chat, quick match, peer-to-peer match, results and stats, friends and blocks, mail, player settings, profile card kept across restart. Implemented: accounts and admin panel. Not in the game: communities and clans.

- PES6's frame and ids with larger records. OBSERVED on two retail clients: login with a Konami ID through `auth.php`, password room, friends, mail, player search, Overall, Weekly and Division rankings (an empty division shows "No ranking data exists."), profile cards, an accepted room invitation, a room match and a Quick Match to stored results. Over the internet, two clients behind one address with one CD key linked to both accounts played a Ranking Match room.
- Built, never sent in a driven path: ranking page `0x4e20` and message-menu poll `0x43f0`.
- Several ids (`0x4164`, `0x4340`, `0x6110` and others) get the default status the client parses. In-match demo chat is relayed, not driven.

See "PES 2009" in `STATUS.md`.

## PES 2010

Tested: login, lobby and rooms, quick match (1 vs 1 ranking), peer-to-peer match, results and stats, chat, friends, black list, user search, short mail, profile card, match history, Overall, Weekly and Division Rankings. Implemented: accounts and admin panel, persistence. Not implemented: communities and clans (the PC build has none, nor competitions). The client sends no player settings.

- Key-value generation: PES 2013's frame and keys, own vocabulary (READ). OBSERVED: login to gate port 28010 through `gameid_auth`, Lobby 1, a room, a match through penalties, result stored and sent to both (`CMD_GET_GAMEADDPOINT`).
- Reply layouts reuse PES 2013's where the readers matched; PES 2010 spellings differ (chat `channel`, black list `list_num`/`blist`, search `list`). The ranking table needs the url list to begin with `RANK`.
- A match ended by a lost connection is stored as a forfeit.
- 2 VS. 2 Ranking Match with a local guest per console was played and stored (fixed 10 minute match time); the client offers no 2 VS. 2 Friendly Match.
- OPEN: the lobby rows' division is built, not run.

See "PES 2010" in `STATUS.md`.

## PES 2011

Tested: login (also a panel account), lobby and rooms, team selection, Quick Match (Ranking 1 vs 1, Ranking 2 vs 2, Friendly) and room matches to full time (also over the internet), Master League Online (clubs, match with income, transfer search and signing, rated and priced by the client's function when `[pes2011] game_dir` is set), Competition entry and qualifying matches, community login, Division Rankings, friends and mail (`docs/pes2012-friends-mail.md`). Implemented, not driven: accounts and admin panel, chat. OPEN: team ids read from this client, community leagues.

- PES 2013's watch-list generation (`CMD_REQWATCHL_*`, `block_id`) with the earlier `CMD_SEND_IPANDPORT`, READ from the unpacked disc executable (`corpus/pes2011/reference/`). OBSERVED: gate port 4010, Konami ID login through `gameid_auth`, Lobby 1 and a room.

See "PES 2011" in `STATUS.md`.

## PES 2012

Tested (OBSERVED, `STATUS.md`): gate port 19010 with PES 2011's replies, Terms of Use, PES 2013-era login handshake, player creation, online top menu; Quick Match to full time with the result stored (`CMD_WATCH_GAMEADDPOINT` with `NORMAL_END`; also over the internet); Ranking 2 vs 2 with a local guest per console (10 minute match time); friendly rooms, friends, black list, mail; Rankings (Overall, This Week's, Last Week's, Division; an empty division says "No Data").

- Communities, Community Match, board; community leagues played to standings.
- Master League Online: clubs, a match with income, market of 7,307 players with signing fee, rated and priced by the client's function when `[pes2012] game_dir` names the install.
- Competition: a Two-Player Cup from entry through three qualifiers to a final decided on penalties, champion on Latest Competition Results, kept across a restart. A cup withdraw sends `CMD_LEAVE_COMPLG`.
- OPEN: four separate consoles for 2 vs 2.
- Wire format is PES 2013's (frame id 0x0060, shared Blowfish key); 348 send sites READ from a dump of the packed executable (`corpus/pes2012/reference/message-table.txt`).

## PES 2013

Tested: login, lobby and rooms, ranked quick match (1 vs 1 and 2 vs 2), peer-to-peer match, results and stats, friends, communities. Implemented: accounts and admin panel, chat, player settings, persistence. The PC client has no mail, user search or black list. A Friendly Match Lobby room match was played over the internet.

OBSERVED on two retail clients: Open Community, a Lobby 1 room, a full match to 1-0 with the result pushed to both (`CMD_WATCH_GAMEADDPOINT`) and stored, a ranked Quick Match over NTL to a recorded result.

- **Communities**: Tested (create, search, join; 1 VS 1 sessions with rematch; standings and division board; Group Completion from Ranking Match wins, league pages from `[pes2013] game_dir`). Inter Community Match was run only with a test-only phantom member per side; a full match needs two consoles per side.
- **Cups**: Tested (Two-Player Cup: entry, team select, three qualifiers, final bracket, "Winner", Competition Results). OPEN: a final decided on the pitch.
- **Ranked 2 vs 2 (local guest per console)**, **Lobby rooms** (`CMD_JOIN_ROOM`), **Divisions** (the PC client shows no player division): Tested.
- **Ranking Match ranking**: Tested (rating or Sort key, Online Ranking from the `RANK` url, Online Record with last 20 results). OPEN: `teamLog` is filled from stored history, unit-tested only.
- **Free 2 vs 2 / 3 vs 3 (up to eight consoles)**: tested with two consoles against COM. A free match counts once in the community's "Multi-player Free Match" figure, never in 1 vs 1 head-to-head. OPEN: more than two consoles, local guests.
- **Master League Online**: Tested (club, game plan, an ML match booked to both clubs). Market prices use the client's rating when `[pes2013] game_dir` is set (READ). OPEN: Sign Player screen not run.

## PES 2018

Support level `Verified`. Detail: `docs/pes2018-bringup.md`.

- OBSERVED: gate, Terms, login, home screen, Quick Match and Cancel. Two clients: Friendly Match Lobby, Quick Match and Online Divisions to full time with results stored; Rating and Win-Loss boards; Co-op Casual Match 3 vs COM through the game relay. One client: myClub creation and a VS COM match (GP credited).
- OBSERVED, clans (two clients): create, search, request, accept, leave, Clan Rankings.
- OBSERVED, internet: a server-paired match was stored on a copy of the game that does not run under Steam (linked Steam ID plus downloaded secret). The Steam copy faults at its own start-up, before any connection.
- OPEN: clan invite, expel and clan match.

## PES 2019

Support level `Verified`. Detail: `docs/pes2019-bringup.md`, `docs/coverage.md`. HTTP replies are MessagePack (PES 2018's are JSON) under a `/pes2019` prefix.

- OBSERVED, one client: gate, Terms, login, Quick Match and cancel; myClub creation and a vs COM match in play (stored result not seen).
- OBSERVED, two clients to full time: Friendly Match Lobby and rematch, Quick Match, Online Divisions, five Overall Ranked boards, Co-op 3 vs COM through the game relay with Follow screens.
- OBSERVED: Last 20 results show names, scores, emblems.
- OBSERVED, clans: create, search, request, accept, leave, D1 Clan Rankings.
- OBSERVED, internet: a server-paired match was stored.
- OPEN: clan invite, expel and clan match.

## PES 2020

Support level `Verified`. Detail: `docs/pes2020-bringup.md`. Served by PES 2021's handlers (gate TCP 10000, frame, keys, MessagePack bodies, identity and lobby vocabulary, READ from its image), with its own `/pes2020` HTTP prefix, so it gets no PES 2021 live data. It takes PES 2019's nation record and HTTP STUN-address lookup.

- OBSERVED, one client: gate, Terms, login, top menu, Quick Match search and cancel.
- OBSERVED, two clients: Quick Match (relay) with a rematch and Online Divisions to full time; Friendly Match Lobby room match to full time through the TURN relay (`[turn] enabled`; the lobby asks for no relay); Co-op 3 vs COM reached the pitch with Follow screens; myClub creation.
- OBSERVED, clans: create, search, request, accept, D1 Clan Rankings.
- OBSERVED, events: an `[[events]]` entry under myClub > What's On > Online Challenge Cup, with entry, a relay match, rating screen and "Competition Cleared" awards. Events need `[myclub] pes2020_game_dir` for club creation. A panel-made vs COM event is listed and entered live; its matches count for the event.
- OBSERVED, myClub: agent signing conditions sum to 100%; a manager hired for 5,000 GP.
- OBSERVED, internet: a server-paired match was stored.
- OPEN: peer to peer was not established; intermittent client watchdog aborts in relay room matches; clan leave, invite, expel, clan match. Friends and mail are not in the game.

## PES 2014

Support level `Verified`. Detail: `docs/pes2014-bringup.md`. READ: gate TCP 9010 on `pes14-pc-gate.winning-eleven.net`; PES 2013's frame and keys; JSON body behind the 2021 inner header. Vocabulary is PES 2013's minus communities, friends and mail, plus PES 2017's matching commands. Friends are not in the game (its one friend command is on no screen). No Online Divisions: division names have no codec.

- OBSERVED: five flags hide the online entries and nothing offline sets them, so the hook writes them. Then two clients played a Friendly Match Lobby room, Quick Match and Ranking Match to full time with results stored, and a Ranking Match with a local guest on each client (needs DirectInput).
- OBSERVED, Master League Online (two clients): Quick Match (`matching_type` `ML_RANK`) paired two clubs and the match was booked to both (the client marks it with `CMD_GET_ML_CAPACITY_BONUS_LIST`). One client: signing, releasing, Favourite Players, Change League.
- OBSERVED, internet: a Ranking Match was stored.
- READ: `multilobby` is the Team Play Lobby (`MULTI`); a Ranking Match search can carry a local guest (`has_guestplayer`), paired only with another guest search. The game link is PES 2015's client-server stack under an older DLCP layer (`docs/konami-game-relay.md`, "PES 2014"), offered by the relay hub to Team Play rooms when `[game_relay]` is on. Match load stalled on port 8 (fixed in the hub, rerun pending).
- OPEN: a Master League match with a winner; direction keys held every 2 seconds ended in `SYNC_FAILED`. The Team Play Lobby and a guest search were OBSERVED on retail clients (`docs/coverage.md`).

## PES 2015 and PES 2016

Support level `Verified`. Detail: `docs/pes2015-2016-bringup.md`. Served by PES 2017's handler chain. Gate TCP 15800, PES 2014's frame with a MessagePack body. Neither has community, clan, follow or Master League Online commands, and friends, follows and mail are not in the game.

- READ: both menus name the Team Play Lobby (`MULTI`), Online Divisions, myClub and `ONLINE_COMPE`; PES 2016 adds events. The Team Play relay (CS link keys READ from both images) is offered to Team Play rooms only; a guest search pairs only with another guest search.
- OBSERVED, two clients each: gate, Terms, login, menu; Friendly Match Lobby, Quick Match and Online Divisions played to the result; boards list both players. Internet matches stored.
- OBSERVED, Team Play with `[game_relay]` on: room listed apart from Friendly rooms, joined, played to full time through the relay on both titles. Without a held direction key both clients call the match off (`NO_OPERATION`).
- OBSERVED, online competitions: an `[[competitions]]` cup entered and a 5 minute match played, with PES 2017's replies.
- myClub uses PES 2017's handlers; cards, managers and agents come from the operator's install (`[myclub] pes2015_game_dir` / `pes2016_game_dir`; empty without the key; `docs/pes2015-2016-bringup.md`). OBSERVED on PES 2015: club creation, Club House, Squad Management, Hire Manager. Sign Player: Top Agent listed nothing and VS COM froze before a result.
- OPEN: PES 2016 myClub; a guest search; an event entry.

PES 2015 and 2016 share gate 15800 and PES 2017 to 2021 share 10000; one listener per port identifies each connection's title. A full layout is 20 TCP ports. BUILT, tested without a client (`docs/networking.md`).

## PES 2017

Detail: `docs/pes2017-boot-sequence.md`, `docs/coverage.md`.

- Tested: login, lobby and rooms, Quick Match, peer-to-peer match, results, Team Play, Online Divisions, myClub boards; a server-paired match stored over the internet. Implemented: accounts, panel, chat, settings, persistence. Not in the game: friends, follows, communities, mail.
- OBSERVED: Quick Match paired two clients and played to full time with the result stored (the peer link needed the `IP_TOS` fix in `tools/dnshook/src/sockopt_hooks.rs`);
- Team Play Lobby, Tested: join through the game relay, a full match with the same score on both, the host's Match Time reaching the guest, return to the room.
- Online Divisions and myClub, Tested: Divisions screen; myClub Ranking and Ranking (Sim) boards; cards from the operator's install and a vs COM match to its result. Events: Implemented.
- OBSERVED, online competitions: `[[competitions]]` in `revoserver.toml` (id 100 or more, capacity 2, 4, 8 or 16) defines the cups. The client needs URL list kind `ADFILE` (the path answers 404) or reads address 0 and exits; `entry_limit` is an array of text; `CMD_GET_COMPLG_MYRESULTS` must carry `npid` and `score` as documents (decoder `0x3fa211b`). Two clients entered, paired by "To Next Match" (`matching_type="COMPE"`) and played 5 minutes to full time.
- CHOSEN: Manager Info's skill fields (`overall`, `management`, `adaptability`, `adaptability_rate`), not yet looked at on a client; Total Costs reads 0/0.
- OPEN: the competition playoff round and a match with a winner; events (`[[events]]`) not opened.

## PES 2021

Tested: login, Quick Match, peer-to-peer match, results, clans, lobby and rooms, follows, persistence across a restart. Implemented: accounts, panel, chat, blocks, settings. Not in the game: friends and mail (follows take their place).

Signed login (`NSID2`, `NSID2B`, `[auth] steam_login = "bound"`) is server side only; no client sends it yet (`docs/admin.md`). It applies to PES 2017 to 2020 and FL27.

- OBSERVED: Quick Match paired two clients, played 90 minutes peer to peer, result stored; a server restart left accounts and settings intact.
- OBSERVED, internet: two server-paired clients played through the TURN relay to full time, stored. The client calls a match off without continuous pad input.
- FL27 (a total conversion that hides the online menu): `tools/fl27-online` restores it (`docs/fl27-online.md`). OBSERVED: it logs in, reaches Online Divisions, and two clients played Quick Match through the game relay in sync to 32 minutes (full-time result not checked). With `[web] fl27_dll` set, the panel offers an FL27 zip (both DLLs, linked Steam id); two clients from it played in sync to 36 minutes.

Game modes:

- **Online Divisions**: Tested.
- **Matchday**: Tested (from an operator schedule).
- **Events, eFootball League**: Tested (a `COM` event played to completion). Implemented: the league main menu's division (the screen shows it not found).
- **Team Play Lobby**: Tested with two clients (11 vs 11 through the game relay). `PES21_PHANTOMS` adds ten made-up members, who send no input, so the match is called off for idling. OPEN: a real match to full time, more than two real clients.
- **Friendly Match Lobby**: Tested with two clients: two matches to full time in one room. OPEN: a third player taking the guest's place.
- **Live Update**: Tested: an operator's package is downloaded and installed; a client already holding it fetches nothing.
- **Co-op (vs COM and online)**: Tested (Casual Match 3 vs COM through the game relay to full time; a clan owner's match room joined from the list, with level and courtesy refusals). Built, OPEN: the post-match level screen (the client did not ask for it).
- **myClub**: Tested: club creation, starter squad, managers, contracts, signings, rewards, Records, training, trades, the auction house, vs COM and Ranked matches between two clients with weekly points on the Division 12 boards, and a weekly season's end. OPEN: the eFootball point store. With no agents or products configured the server offers a default set (four agents, five item products; `[myclub] default_market`, CHOSEN prices). The auction house is off by default (`[myclub.auctions]`).

### myClub, history

Cards, managers and clubs come from the operator's own install (`[myclub] game_dir`, or `pesdb_dir` for files `revoserver --extract-gamedata` copies out); nothing from the game is in this repository. OBSERVED: club creation, 18 starter players with real names, managers, starter loan, login bonus, achievement reward.

## Implemented but not driven by a client

Everything marked Implemented for PES 2013, 2017 and 2021 (chat, social, mail, settings, persistence, except the PES 2021 restart case above) is covered by tests on a real `World` and SQLite; no retail client has driven it.

## Gate hostnames by generation

Two naming schemes, and the break is between 2013 and 2017. The 2017 and 2021 names are READ from each game's string table.

| Generation | Gate hostname |
|---|---|
| PES6 | `pes6gate-ec.winning-eleven.net` |
| PES 2013 | `pes13-pc-gate.winning-eleven.net` |
| PES 2017 | `pes17-pc-gate.cs.konami.net` |
| PES 2021 | `pes21-x64-gate.cs.konami.net` |

The panel's PES 2021 configuration (shared by FL27) blocks `ntl`, `ntlus`, `ntleu`, `ntljp` and `info` `.service.konami.net`, which the game looks up (OBSERVED), so the game never reaches them. The server can answer them: `GateInfo.php` returns a minimal `200` text reply for PES 2017 to PES 2021 and the info path answers `200` (READ from the FL27 client, not observed on a client), but the generated configuration does not send those names here.

PES 2017 and PES 2021 share the `onlinelogin::TaskConnectGate` class.
