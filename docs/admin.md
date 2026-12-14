# The admin panel

The account panel (`crates/pes-server/src/web.rs`, `[web]` in
`revoserver.toml`) grows an admin section for any account with the admin flag
(`revoserver --create-admin`, or `/admin/accounts/<id>/grant-admin`). This
covers what it can do, how it reaches the live game World, and what is
deliberately left out.

## Reaching the World

The panel and the game runtimes share one process, and the World only talks
to its callers by message passing, a turn at a time. Two bridges exist:

- **World to panel.** `main.rs`'s runtime observer refreshes two boards after
  every turn: `OnlineBoard` (`World::online_players`) and `RoomBoard`
  (`World::room_board`). The panel reads the last published snapshot; it never
  blocks a request on the World.
- **Panel to World.** `WebApp::with_runtime` gives the panel a
  `pes_runtime::RuntimeHandle`, the same handle a connection task uses to
  submit commands. An admin action sends a `Command` over it
  (`RuntimeHandle::try_send`) and returns immediately; the World applies it on
  its next turn. Nothing in the panel waits for that turn to happen, the same
  way a game client's own commands are fire-and-forget from the connection
  task's point of view.

A deployment with no game runtime behind the panel (a test, or the panel run
standalone) has `runtime: None`: the actions below still record an audit
entry and redirect, they just have nothing to reach.

## Accounts

`/admin` lists and searches accounts. `/admin/accounts/<id>` shows one
account's detail and its game profiles, with forms for:

- **Ban / unban**, with a reason. A ban is enforced twice: `resolve` (every
  era's `LoginBackend::login*`, PES6's `0x3003`, PES 2013's
  `gameid_auth`/Konami-ID, PES 2017/2021's Steam login) already refuses a
  banned account's next login attempt, so this half needed no change. What is
  new is ending a session already under way: banning drops the account's web
  sessions (`drop_sessions_of`, unchanged) and sends
  `Command::AdminDisconnectAccount` over the runtime, which the World turns
  into `Effect::Disconnect` for every live connection on that account
  (`World::conns_for_account`) - a crashed client reconnecting under the same
  account before the ban is checked again does not slip through, because both
  connections close. A ban also revokes PES 2010-2013's Konami ID login
  cache (`konami_login.rs`): that cache checks a `gameid_auth`-issued secret
  against whatever `MSG_REQAUTH`/`CMD_LOGIN` presents, never the account's
  live status, so a login already cached under the banned account's username
  (up to `konami_login::ISSUED_TTL`, 24 h) would otherwise still work after
  the ban. `WebApp::with_konami_logins` gives the ban action the same
  `KonamiLogins` handle the TCP login path already shares, and it looks up
  the account's `username` (what that cache keys on) to revoke it.
- Reset password, grant/revoke admin, relay on/off, link/unlink a SteamID by
  hand, delete a profile.
- **Delete / restore account.** A deleted account is kept but every login
  is refused (a PES5/PES6 login gets `ffffff10`, as for an unknown one; the
  panel login says the name or password is wrong) and its sessions end;
  restoring it lets it in again. A ban lifted while it is deleted leaves it
  deleted.
- **Sanctions.** A ban takes a number of days (0 is permanent), and a warning
  (with its own days) can be given and lifted. Each is a row of the account's
  history (`sanctions`: W warning, B ban, I inactive; reason, start, end,
  standing or ended), listed on the page. An hourly job ends the ones whose
  time is up; a ban ending lets the account in again unless another ban
  stands.

### Creating an account

`/admin/accounts/new` (linked as "Create account" in the admin nav) makes an
account without self-registration, whatever `[web] registration` says. Fields:
username, password (empty generates one, shown once on the result page),
optional email and an Administrator checkbox. It uses the panel registration's
rules and storage (username rules, argon2 hash, unique name, a game password
generated at once), so the account links a CD key, Konami ID or Steam id like
any other. It skips the invite, captcha and per-address allowance, is active
even with `signup_approval` on, and counts a given email as verified. The
action is written to the audit log as `account-create`.

The first admin has no panel to create it, so it is made on the command line:
`PES_ADMIN_PASSWORD=... revoserver --create-admin <name> --config
revoserver.toml` (creates the account if missing and grants the flag; see
`docs/setup.md`).

## Automatic sanctions

`[moderation] enabled = true` (off by default) adds two rules, every number
chosen:

- Once a week (each Monday 00:00 UTC, the first one after the server starts):
  an account with 3 or more disconnects in the last 7 days
  and no standing warning is warned for 7 days; with 7 or more, unless it was
  banned in those 7 days, it is banned for (1 + bans already served) x the
  last 30 days' disconnects in tens, rounded up, days, and disconnected.
  Disconnects are dated in the database's `disconnect_log` as they are
  stored.
- A chat line that hits a banned word (`[chat] banned_words`) bans its
  sender for 1 + 2 x bans already served days, and disconnects it.

## Live actions

- **Kick** (`/admin/online/kick`, from a row on `/admin` under "Online"):
  `Command::AdminKickConn` disconnects one connection, named by the id the
  online board already carries (`OnlinePlayer::conn`). Unlike a ban, this does
  not touch the account - a second connection on the same account stays up.
- **Mute** (`/admin/online/mute`, `/admin/online/unmute`): `Command::
  AdminMuteAccount { account, until }` refuses that account's lobby, room and
  private chat with `Reject::Muted` until `until` (Unix seconds); `Admin
  UnmuteAccount` lifts it early. The mute lives in the World's memory,
  keyed on the account so it follows every connection that account has open,
  and is also durable: applying it emits `Event::AccountMuted` (unmuting
  emits `Event::AccountUnmuted`), which `pes-storage-sqlite`'s `muted_accounts`
  table records the same way a runtime IP ban does. At start-up,
  `Stored::seed_mutes` (`durability.rs`) restores every row into the fresh
  World, dropping any whose `until` has already passed by wall-clock time
  rather than reinstating an expired mute - a restart during an active mute
  now keeps it in effect, and one taken after it expired does not bring it
  back.
- **Close a room** (`/admin/rooms`, "Close"): `Command::AdminCloseRoom` empties
  a room the way its owner leaving it would - every occupant is sent back to
  the lobby one at a time through the same `remove_from_room` a real
  `LeaveRoom` uses, so a match in progress is abandoned under the room's usual
  rule (it counts against whoever was playing), not a bespoke one. On a
  key-value title nobody's connection closes; only the room does. A PES5/PES6
  client has no message that takes it out of a room it did not ask to leave
  (observed: sent the leave reply, a PES6 client stayed on its room screen), so
  a fixed-binary room's occupants are disconnected, and reconnect.
- **End a match, no contest** (`/admin/rooms`, "End match"): `Command::
  AdminEndMatch` resets a room's match state to idle with no `MatchCompleted`
  or `MatchAbandoned` event - unlike closing a room, this charges nobody and
  records no result. A no-op on a room with no match in progress.
- **Tell every player** (`/admin/rooms`, `POST /admin/broadcast`): one line
  to everyone with a profile selected, now (`RuntimeHandle::notify`).
- **Scheduled shutdown** (`/admin/rooms`, `POST /admin/shutdown` with `at`
  as `HH:MM` UTC; `POST /admin/shutdown/cancel`): every player is warned
  "WARNING!!! System shutdown at HH:MM! Current server time: HH:MM" when it
  is set and every five minutes until then (inferred wording and cadence),
  and at the time the process takes the same graceful path as `SIGTERM`,
  grace period and backup included. Held in memory: a restart forgets it.

## Account notifications

Email verification and password-reset links do not go through `crate::mail`
directly; they go through `crate::notify::NotifierChain`, an ordered list of
channels tried until one delivers (`[notify] channels` in the config, see
`Config::notify_channels`'s doc for the default). The in-game channel
(`GameChatNotifier`) reaches the World the same way the live actions above
do - a new `Command::AdminNotifyAccount { account, text }`, which sends a
server line (`Message::ChatPosted`, `from_name = "SERVER"`) to every live
connection of one account, same rendering path `broadcast_notice` uses for a
server-wide line - but it is deliberately never used to carry a
verification link or a reset credential; see `docs/security.md` section 5 for
why, and `notify.rs`'s own module doc. Whether the account is online is read
from the same `OnlineBoard` the admin panel's own online list reads, not a
fresh World query, so this never blocks the panel's request on the game
runtime. A password reset with no `email` or `webhook` channel configured
tells the visitor plainly that this server cannot send one and to contact an
admin - see `WebApp::do_forgot_password`.

## Runtime IP bans

`/admin/ipbans` lists, adds and removes banned addresses. `AccessPolicy`
(`crates/pes-era-fixedbinary/src/access.rs`) keeps its banned list behind a
lock rather than fixed at construction, so a ban here applies to the very next
TCP `accept` on every game listener - no restart needed. A `banned_ips` SQLite
table persists the list; it is loaded once and merged with `[access]
banned_ips` from the config file when the panel starts (only reachable with
the panel on, which is also the only way a runtime ban is ever added, so
nothing is lost by not loading it earlier). Config-file bans and panel bans
end up in the same in-memory set and are indistinguishable once loaded; only
the panel's own bans are in the database and can be lifted from `/admin/ipbans`.

An entry, in the config file or on the panel, is an address (`a.b.c.d`, or
IPv6), a prefix (`a.b.c`, `a.b.c.`, `a.b`: eight bits per octet given) or a
CIDR block (`a.b.c/N`, `a.b.c.d/N`, missing octets zero). A config entry that
reads as none of these is logged and skipped; the panel refuses it. A banned
address cannot register an account either.

The same page sets the PES5/PES6 user cap until the next restart
(`POST /admin/settings/max-users`, 0 to 1000; zero is no cap).

In game, an account holding the admin panel can type in lobby or room chat
(the line is never relayed; anyone else's `#` line is ordinary chat):
`#kick <profile>` (disconnects that player, never another admin),
`#supersay <text>` (to every player, on the private and the lobby scope),
`#getusername <profile>` and `#getipaddress <profile>` (answered to the
admin alone from SYSTEM), and `#shutdown HH:MM` (UTC, as the rooms page's
shutdown). Admin rights reach the game within a minute of being granted.

It also turns **maintenance mode** on and off until the next restart
(`POST /admin/settings/maintenance`, `on=1` or `on=0`). While it is on, the
PES5/PES6 news list is one item, "<server_name> v<version>", saying the
server is in maintenance mode; every game connection (any title) is closed as
it arrives; no fixed-binary room is opened, joined or challenged; and a
player whose match is recorded is disconnected a second later. Players
already in the lobby stay until their match ends or they leave.

The same page also lists **pinned accounts**, under `[access] pin_login_ip`
(see `docs/security.md`): every account `AccessPolicy` has pinned to the
address it first logged in from this process's lifetime, with an "Unpin"
button per row (`/admin/ipbans/unpin`, audited like every other action here).
Unpinning does not ban or disconnect anyone - it only clears the pin, so the
account's next login from any address pins it there instead, which is the
fix for a player whose own address legitimately changed. Pins are **not**
persisted: they are an in-memory defense against a stolen bearer token being
replayed from a different network while this process keeps running (see
`docs/security.md` section 3), not a fact worth surviving a restart, and a
restart already clears every pin on its own - adding persistence here would
only recreate the very lockout this admin action exists to relieve, for
players who logged in again from a new address before the operator noticed.

## Which game a page applies to

A page that applies to some games, or to every game ("Applies to: Every game" on
`/admin/matches`), says so in one short muted "Applies to" line under its heading
(the `ui::games_line` helper); any explanation goes in a separate muted sentence.
The line is the same on `/admin/cups`, `/admin/events` and each section of it, and its entry on the `/admin` landing page says it too. A
page that lists records of several games has a Game column, which shows the
game's name ("PES 2013"), and a Game select above the list: the games with
records in it plus "All games", sent as `?title=pes2013` and kept when the
list's search is used. A game with no records is not offered. Every filter has
the same look: a Game label, the select and a neutral "Filter" button with no
icon (the chat log puts its search box and the select in one form with one
"Search" button). Every table on an admin page sits in a scrollable wrapper, so
a wide one scrolls inside its card and is never clipped; the myClub tuning forms
wrap their fields under the agent's name.

| Page | Games | Game column and filter |
|---|---|---|
| Rooms `/admin/rooms` | all | yes |
| Chat Log `/admin/chat` | all | yes (filtered in the query, so the 500-line limit applies to the chosen game) |
| Reports `/admin/reports` | all | yes |
| Competition Reports `/admin/competition-reports` | PES 5, WE9, PES 6, WE 2007 | yes |
| Client Errors `/admin/errors` | all | yes, on all four tables; an error from a player not online has no game and shows "-" |
| Logins `/admin/logins` | all | column only |
| Lobbies `/admin/lobbies` | all | one card per game |
| Divisions `/admin/divisions` | PES 5, WE9, PES 6, WE 2007, PES 2008 to PES 2013, PES 2015 to PES 2021 (none in PES 4 or PES 2014) | one table per game, Game select |
| Manage Groups `/admin/groups` | PES 6 and WE 2007 groups, PES 2011 to PES 2013 communities, PES 2018 to PES 2021 clans | game in each card title, Game select |
| Manage Clubs `/admin/clubs` | PES 2011 to PES 2021 (Master League Online to PES 2014, myClub from PES 2015) | yes |
| myClub `/admin/myclub` | PES 2015 to PES 2021 (PES 2021 agents and store, PES 2015 to PES 2020 card agents) | one section per game |
| Cups `/admin/cups` | PES 5, WE9, PES 6, WE 2007 | - |
| Events `/admin/events` | myClub events PES 2016 to PES 2021 (played on PES 2018 to PES 2021), eFootball League PES 2017 and PES 2021, Matchday PES 2021, Competition > Online cups PES 2011 to PES 2019; each section has its own line | - |

The player pages say the same: `/groups` and `/club` carry the "Applies to"
line, `/transfers` names PES 2011 to PES 2014, `/competitions` PES 5, WE9,
PES 6, WE 2007 and PES 2011 to PES 2019, `/events` (the same myClub events) PES 2016 to
PES 2021, and `/pes4` PES 4 and WE 8. The ranking pages (`/leaderboard`,
`/standings`, `/champions`, `/live`, `/matches`) already carry a game bar of
the games with players. The games come from the online-modes table in
`docs/titles.md`.

## Views

- `/admin/rooms` - every lobby's rooms: game, lobby, room name, occupant
  count, phase, score, match time (the first byte of the room's last game
  settings, `0x436c`), and the Close/End-match buttons above. The Game select
  narrows the list to one game.
- `/admin/matches` - the last 200 recorded matches (`SqliteStorage::
  recent_matches`), newest first, 50 to a page: match id, game, when it was
  played (UTC), home and away names, score and result, with a game filter
  (`?game=pes2013`) that survives paging. A match record carries no title, so
  the game is the one the home player's profile was last played on
  (INFERRED). Edit opens a form with labelled score fields; Delete asks first.
- `/admin/chat` - the chat log, searchable by sender name or text substring,
  with a Game column and a Game select.
- `/admin/reports` and `/admin/errors` - player problem reports and what
  clients reported about themselves, each with a Game column and a Game select.
- `/admin/audit` - every admin action, newest first.

A player's own record, rank and recent matches already show on
`/admin/accounts/<id>` through the players list and `SqliteStorage::stats`;
`/admin/matches` is the server-wide view rather than a per-player one, which
would filter the same table by profile id.

## Coverage by title and mode

What the panel offers for each mode of `docs/titles.md`. `n/a` marks a mode the
game does not have. Codes by column:

| Column | V (visitor, needs `[web] public_stats`) | P (signed-in player) | A (admin) |
|---|---|---|---|
| Rooms | `/live` lobbies, rooms, matches | `/dashboard` live matches (PES4/WE8: `/pes4`) | `/admin/rooms`: close, end match |
| Quick match | `/live` queue sizes, `/matches` | - | `/admin/matches`: correct, delete |
| 2v2/co-op | `/matches` | - | `/admin/matches` |
| Communities/clans | - | `/groups` | `/admin/groups` |
| Cups/competitions/events | `/competitions`, `/events` | - | C E `/admin/cups` (PES5/PES6 families, one page): the in-game Competition cups (PES 6) are created, edited, opened, closed and deleted in its first section, and panel-run knockout cups (PES5/PES6 families) in its second, R `/admin/competition-reports`, C E `/admin/events`: create, edit, delete events, leagues, Matchdays and Competition > Online cups |
| Divisions | `/standings`, `/champions` | `/dashboard`: division, closed seasons | C `/admin/divisions`: set division and season points (key-value titles) or ladder points (PES5/PES6 under the ladder rule) |
| Rankings | `/standings`, `/leaderboard`, `/player/<id>` | `/dashboard`: rank, rating | `/admin/matches`: a corrected score moves the rating |
| Friends/mail | - | `/friends` (read only) | R `/admin/accounts/<id>`: friends, followers, follows, blocks; C `/admin/mail` (send) |
| Master League/myClub | `/transfers` (PES 2011 to PES 2014: recent signings and releases, the signing window) | `/club` | `/admin/clubs`: inspect, set balance, reset; E `/admin/myclub`: PES 2021 agent prices, draw rates and windows, store product prices and windows; PES 2015 to PES 2020 card agent price, draws, window and Off |

| Title | Rooms | Quick match | 2v2/co-op | Communities/clans | Cups/competitions/events | Divisions | Rankings | Friends/mail | Master League/myClub |
|---|---|---|---|---|---|---|---|---|---|
| PES4/WE8 | P | n/a | n/a | n/a | n/a | n/a | n/a | n/a | n/a |
| PES5 | V P A | V A | n/a | n/a | V C | V P A | V P A | P A | n/a |
| WE9/WE9 LE | V P A | V A | n/a | n/a | V C | V P A | V P A | P A | n/a |
| PES6 | V P A | V A | V A | P A | V C | V P A | V P A | P A | n/a |
| WE2007 | V P A | V A | V A | P A | V C | V P A | V P A | P A | n/a |
| PES 2008 | V P A | V A | n/a | n/a | n/a | V P A | V P A | n/a | n/a |
| PES 2009 | V P A | V A | n/a | n/a | n/a | V P A | V P A | P A | n/a |
| PES 2010 | V P A | V A | V A | n/a | n/a | V P A | V P A | P A | n/a |
| PES 2011 | V P A | V A | V A | P A | V | V P A | V P A | P A | V P A |
| PES 2012 | V P A | V A | V A | P A | V | V P A | V P A | P A | V P A |
| PES 2013 | V P A | V A | V A | P A | V R C E | V P A | V P A | P A | V P A |
| PES 2014 | V P A | V A | V A | n/a | V R C E | n/a | V P A | n/a | V P A |
| PES 2015 | V P A | V A | V A | n/a | V R C E | V P A | V P A | n/a | P A E |
| PES 2016 | V P A | V A | V A | n/a | V R C E | V P A | V P A | n/a | P A E |
| PES 2017 | V P A | V A | V A | n/a | V R C E | V P A | V P A | n/a | P A E |
| PES 2018 | V P A | V A | V A | P A | V R C E | V P A | V P A | P A | P A E |
| PES 2019 | V P A | V A | V A | P A | V R C E | V P A | V P A | P A | P A E |
| PES 2020 | V P A | V A | V A | P A | V R C E | V P A | V P A | P A | P A E |
| PES 2021 | V P A | V A | V A | P A | V R C E | V P A | V P A | P A | P A E |

Gaps, as of this table:

- An admin reads an account's friends, followers, follows and blocks but does
  not edit them; the lists belong to the player. Mail is sent from the panel
  and read in the game.
- Master League squads of PES 2011 to PES 2014 show player names when
  `[pes2011]`, `[pes2012]`, `[pes2013]` or `[pes2014]` `game_dir` names the
  install (its player table, read when the server starts; an id the table
  lacks, and every id when no install is set, shows as `Player <id>`). PES
  2014's table is `Player.bin` in `Data/dt10.cpk` (READ: 184-byte records,
  id first, full name at +0x88, shirt name at +0x5a). Its ids are PES 2013's
  where both have the player (4,619 of 4,679 shared ids carry the same name),
  but 3,292 of the 7,971 ids PES 2013's Master League rosters give a new PES
  2014 club are not in PES 2014's table. With `[pes2014] game_dir` set, PES
  2014 Master League squads, the market's player list and the search by team
  are built from that install's own `Player.bin`, `PlayerAssignment.bin` and
  `Team.bin` (CHOSEN; the start-up log says which source is in use), so every
  squad id has a name. Without it the roster source is PES 2013's database and
  the ids PES 2014 lacks show as `Player <id>`. myClub shows names where
  `[myclub]` names the title's game directory.
- Events, leagues, Matchdays and cups are created, edited and deleted on
  `/admin/events`. The set is kept in the database and wins over
  `revoserver.toml` at the next start; the file is only the starting set.
- `/admin/cups` holds both kinds of PES5/PES6-family cup in two sections:
  the in-game Competition cups (first, below under "Competition menu cups")
  and the panel-run knockout cups (below under "Cups"). Later titles enter
  cups in the game.
- The myClub catalogue is built once at start-up. `/admin/myclub` tunes the
  PES 2021 agents and eFootball point store products over it, and the PES 2015
  to PES 2020 card agents' price, draws, window and Off (below); players,
  managers, pools, presents and achievements stay in `revoserver.toml` and the
  install (seam: they come from the game database, so changing them under a
  running server means rebuilding the catalogue, which is a restart). The card
  agents' draw weights are a seam: those titles draw evenly and every card
  has the lowest rarity, so there is no weight to set until a rarity per
  player is read.
- A game profile is linked to its account at the login that resolved the
  account, on every title: the server records (scheme, World user id) ->
  account in the identity database (`user_links`), once, whatever the
  capitalization the client sent. The id recorded is the one the title stores
  the player under, so `/club`, `/friends`, `/dashboard` and the admin account
  page read it directly. By path: PES5, WE9, PES6 and WE2007 (bearer token),
  PES 2008 and PES 2009 (CD key): the account's own id. PES 2010 to PES 2013
  (Konami ID check): `bridge::stable_id` of the ID as typed, scheme `konami`.
  PES 2014: the `pid` of the Konami ID's account id, recorded at the same
  check. PES 2015 to PES 2021 (Steam id or, on a PC without one, the login
  digest): the title's `pid`, recorded at the `CMD_LOGIN` the account gate
  admitted. Recording happens in open mode as well. A user id already linked
  to another account stays with the first and the second is logged
  (`user id already linked to another account`); nothing of the first is shown
  to the second. Data from before the links existed is still found by the old
  recomputation (username hash, as stored and lower case; linked Steam id),
  which skips a hash another account's username gives or another account's
  link holds. A profile is only reachable after its owner logged in once on
  this build.

## Divisions

`/admin/divisions` lists each title's ranked profiles with rank, division,
points and, for the key-value titles, the season under way (matches played of
`season_matches`). `?title=` shows one title, `?q=` searches by name. The
page applies to PES 5, WE9, PES 6, WE 2007, PES 2008 to PES 2013 and
PES 2015 to PES 2021; PES 4 and PES 2014 have no divisions.

Divisions are stored for one family of titles and derived for the other:

- **Key-value titles** (PES 2010 to PES 2021, listed where they have ranked players): the World keeps a standing per profile, the
  division (1 is the top, up to `[divisions] divisions`) and the league points
  of the season under way. The form sets either one; a blank box keeps the
  value. The division must lie in 1 to `divisions`, the season points in 0 to
  `season_matches` times (3 + `strength_bonus_max`), the most a season can earn
  (the rules' own range). A season that ends later still promotes or relegates
  by its points, so a correction is not a lock.
- **Fixed-binary titles** (PES5, WE9, PES6, WE2007, PES 2008, PES 2009) keep no
  division. It is worked out from the profile's
  points on every read, and the points from the whole record (or, under
  `[ranking] points = "ladder"`, from the ladder points). Under the ladder rule
  the form sets the ladder points (0 to 1000) and the division follows them.
  Under any other rule the page says the division is derived and the only way
  to move it is a corrected match on `/admin/matches`.

`POST /admin/divisions/set` sends `Command::AdminSetStanding`, which the World
applies and stores as it does a match recount (`Event::StatsRecounted`), and
refreshes any copy of the profile already online. The audit log records
`division-set` with the values before and after.

## myClub game data on a small server

myClub (PES 2015 to PES 2021) builds its players, clubs and managers from the
operator's own game install, and a full install is tens of GB. The server
reads only a few files from it (`Player.bin`, `PlayerAssignment.bin`,
`Team.bin`, `Coach.bin`, and `MyclubCoach.bin` for PES 2021, from
`common/etc/pesdb/` inside `Data/dt10*.cpk` and the `download/dt80_*.cpk`
update packs), so the operator extracts those once, from their own install,
and gives the server the result:

    revoserver --extract-gamedata pes2020 "/path/to/PES 2020" ./extract/pes2020

`<title>` is `pes2015` to `pes2021`. The command merges the base pack with the
update packs exactly as the server does at start-up (the last pack holding a
file wins; PES 2015 and PES 2016 read the pack `DpFileList.bin` lists) and
writes the files, zlib-compressed, to `<out dir>/common/etc/pesdb/`. Packs are
streamed, never read whole. Konami's files are never in this repository;
extract only from an install you own.

Sizes of the output per title: PES 2015 0.7 MB (4 files), PES 2016 0.8 MB,
PES 2017 0.9 MB, PES 2018 1.0 MB, PES 2019 1.3 MB, PES 2020 1.7 MB, PES 2021
2.0 MB (6 files, with `MyclubCoach.bin` and a `datapack` file holding the
update pack number). All seven are about 8.5 MB.

Copy the title directories to the server and point `[myclub]` at them in place
of the install:

    [myclub]
    enabled = true
    pesdb_dir = "/games/extract/pes2021"
    pes2015_pesdb_dir = "/games/extract/pes2015"
    pes2016_pesdb_dir = "/games/extract/pes2016"
    pes2017_pesdb_dir = "/games/extract/pes2017"
    pes2018_pesdb_dir = "/games/extract/pes2018"
    pes2019_pesdb_dir = "/games/extract/pes2019"
    pes2020_pesdb_dir = "/games/extract/pes2020"

`pesNNNN_pesdb_dir` and `pesNNNN_game_dir` (and `pesdb_dir` and `game_dir` for
PES 2021) are alternatives per title; setting both is refused at start-up. A
`pesNNNN_pesdb_dir` accepts either the extract directory or the
`common/etc/pesdb` folder inside it. The catalogue built from an extract is
identical to the one built from the install (a test builds both from the same
install and compares them). In a container, mount the extract directory
read-only.

## myClub tuning

`/admin/myclub` applies to PES 2015 to PES 2021 and labels each section with its
game. With no `[[myclub.agents]]` or `[[myclub.store]]`, PES 2021 starts from a
default set (`[myclub] default_market = true`, the default): a Standard Agent
for 10,000 GP, a Premium Agent for 100 coins, a ten-player Premium Agent for
1,000 coins and a Top Player Agent (gold and black only) for 300 coins, all
drawing from every player in the database; and five item products (Contract
Renewal, Manager Contract Renewal, Fitness Recovery (All), Tactical Training,
Special Trainer (L)) for 50 to 300 eFootball points. Every value is CHOSEN, and
a rarity the database lacks is left out of the weights. `default_market =
false` keeps both empty. For PES 2021 (when `[myclub] enabled`) it sets, per
`[[myclub.agents]]` agent: GP and coin price, cards per use (1 to 10), uses per player (0 is
unlimited), draw weights by rarity, the opening and closing time (UTC, a blank
end is open) and an Off switch; and per `[[myclub.store]]` product: eFootball
point price, exchanges per player, the window and Off. Each form is filled with
the values in force. A field left at the configured value is stored as no
change, so Clear returns the configuration's own and `[myclub]` stays the
starting set. The values are checked as start-up checks them (a window that
closes after it opens, a draw weight that leaves a rarity with players in the
agent's pool, prices 0 to 2000000000) and a set that fails changes nothing.

It takes effect for the next request of every client, with no restart: the
agent market list, draw rates, procurable list, agent use and the store list
and exchange read the economy's tuned view (`Economy::agent`, `agents`,
`products`). The set is kept as the `myclub_tuning` server setting and put back
at start; a stored set the catalogue no longer fits (an agent removed from
`[myclub]`) is refused whole with a warning. Audit actions: `myclub-agent` and
`myclub-product`, target `agent <id>` or `product <id>`, detail the stored
tuning as JSON or `cleared`. CHOSEN: the limits and what a window edit means;
nothing a client sends depends on them. Not run on a client: the tuned values
reach the same reply fields the configured ones do, which router and economy
tests check.

The same page sets the PES 2015 to PES 2020 card agents, one table per title
that has a `pesNNNN_game_dir` or `pesNNNN_pesdb_dir` (the agents are `[myclub.card_economy] agents`,
shared by the titles): GP price, players per use (1 to 10), a window and Off.
Draws apply to PES 2019 and PES 2020; PES 2015 to PES 2018 draw one. Where the
agent is paid for decides what Off and the window stop: PES 2015 to PES 2018
buy an agent and use it later, so the market list and buying stop and a held
agent stays usable; PES 2019 and PES 2020 pay at use, so the list and the use
stop. A window's end is told to the client as `agent_end_time` (PES 2019 and
PES 2020; the others have no such field). Draw weights are not offered (see the
gap list). The sets of every title are kept as the `card_agent_tuning` server
setting, `{"pes2019": {"1": {...}}}`, and put back at start; a title or agent
the configuration no longer has is skipped with a warning. Audit action
`myclub-card-agent`, target `<title> agent <id>`. It works before the title's
first client has loaded its catalogue. Not run on a client; router, handler and
tuning tests cover it.

## Clubs, friends and events

`/club` (signed in) shows the account's own clubs, one card per player, with
`?title=pes2020` to filter. A card has the club name, the balance as the title
keeps it, managers, the squad (first 40 rows), the match record and the recent
results.

| Titles | Balance | Squad | Managers | Record |
|---|---|---|---|---|
| PES 2011 to 2013 | Funds | player names (ids without an install), number, rating, games | - | won-drawn-lost, goals, points, streak, history, trades |
| PES 2014 | Funds, league | as above | - | as above |
| PES 2015 to 2020 | GP | cards: games, goals, assists | managers held | VS COM record and last results |
| PES 2021 | GP, myClub Coins, eFootball points | cards with contract left | managers with contract left | VS COM and online record |

`/admin/clubs` lists every club of PES 2011 to PES 2021 (search by player or
club name, `?title=`) with a Game column.
`/admin/clubs/<profile>` shows one with two forms. Set balance writes one
balance (0 to 2000000000) to the record the game handler reads, in the shared
store and as a stored event, so the next game request sees it. Reset club
empties the club the way the game's own reset does (Master League: squad and
funds back to a new club's, name, record and history kept; myClub: club,
squads, cards and record emptied, PES 2021 economy records emptied with
earned achievements and delivered grants kept). The audit log records
`club-balance` and `club-reset`. The change is a read-modify-write of the
player's records; a player in the middle of a club action can overwrite it.

`/friends` (signed in) lists the account's friends, who follows it, who it
follows and whom it blocked, read only, one card per title the account plays
as a Steam title and one for the account's own id. The same cards are on
`/admin/accounts/<id>` under "Friends, follows and blocks", for an admin
reading any account's lists. It is a read, and like every other view on the
panel it is not written to the audit log (only actions are).

`/admin/events` lists `[[events]]`, `[[efootball_league]]`, `[[matchday]]` and
`[[competitions]]` (Competition > Online cups) with New, Edit and Delete for
each. Each section, and its edit form, names the games it applies to: events
are myClub online events of PES 2016 to PES 2021, the eFootball League PES 2021
(and PES 2017's league main menu), Matchday PES 2021 only, and cups PES 2011 to
PES 2019. The page then shows each event's state, matchmaking windows, invite list and
rated players. A form edits the fields an operator normally sets (dates are
UTC, `2026-10-01 18:00`; matchmaking windows are one `days HH:MM minutes` line
each); the Advanced box edits the whole item as TOML and, when changed,
replaces the item. A change is checked with the spellings the start-up path
checks (an unknown value, an end before its start, a reused id, a cup id below
100 or a place count other than 2, 4, 8 or 16 is refused with the reason and
nothing changes), then takes effect for the next request of every PES 2013 and
PES 2017 to PES 2021 client with no restart. The whole set is stored under the
`schedule` server setting. Audit actions: `event-create`, `event-edit`,
`event-delete`, with the item kind and id as the target. OBSERVED, PES 2020
(retail client, server running, no restart): a vs COM event made in the form was
listed under myClub > What's On > vs COM Challenge Cup, entered, its menu
showed the name set in the form ("Panel COM Challenge"), a rename in the form
showed ("Panel COM Renamed") the next time the list and Competition Details
were opened, with the dates set (`28/10 01:00 - 30/11 01:00`), and a vs COM
match then counted for the run (stored `END`, `FINISHWIN`, 1 of 1; a 0-0 match
decided on penalties, with `clear_win_point` 0). An `EVENT`-mode event made the
same way was created and renamed (audit log, live schedule) and not played or
checked on screen: it needs a second client. Entrants' records are
keyed by id: deleting an event leaves its records, so creating an item (or
changing an id) to one that still has stored records is refused with the
reason, and a new id is used instead (CHOSEN; cup entrants live in the World
and are not checked).

## Server

`/admin/server` shows the process (id, start, uptime, CPU as a share of one
core over its life, resident memory, command line), the last lines it
logged (`?lines=`, 10 to 5000, default 30; the last 5000 are kept in
memory) and three switches that hold until the next restart: debug logging
(the log filter becomes `debug`, and back to the starting filter), stored
game settings (`store_settings`) and the roster hash comparison
(`[access] compare_roster_hash`). It can also ask `advertise_ip_url` for the
public address again: a new address goes into the PES5/PES6 server list at
once, and everything else that hands it out takes it at the next start. The online list on `/admin` shows each
player's address with a button that bans it.

## Correcting matches and names

`/admin/matches` sets a recorded match's score or deletes it; Edit opens
`/admin/matches/edit?match=ID`, with the home and away goals of the final
score and, optionally, the goals each side had at the end of regular time (the
rest is extra time; both blank puts the whole score in the first half). Both players
are recounted from their stored matches this season: counts, goals, play
time and streaks come out as if the match had always been so; the rating
moves by the change in that match's rating step, worked from both sides'
ratings before it (later matches are not replayed); the division standing is
left as it is, and a deleted walkout no longer counts against its leaver. An
account page renames one of its profiles, when the name is free and the
player is not online: up to 48 bytes, or 16 for a PES5, WE9 or WE9 LE
profile, the width that client sends and shows (`CREATE_NAME_LEN`).

## The player's own pages

- `/dashboard`: per player the title, rank, rating, points, this season's
  record (W-D-L), goals and streak, the closed seasons' places, the last 10
  results across the account's players, and the matches being played now (the
  World's last published room snapshot, the account's own marked).
- `/account/settings`: country, favourite team (40 characters) and bio (200),
  the email card, the website password, and the browsers signed in (address,
  sign-in time, last active) with a sign-out for each other browser or all of
  them. A session is shown by a short hash of its cookie, never the cookie.
- The country is asked for on `/account` and `/dashboard` until it is set.
  It is stored on the account as an ISO 3166 alpha-2 code and is a site-side
  value: no game reads it yet. Each title keeps its own numeric country table
  (PES 2013's is `country` in `CMD_SET_PLAYERPROFILE`, kept per profile as the
  client sent it), and mapping the code to those tables, and sending it from
  the site to a profile, is not built.
- The in-game avatar is drawn on the public pages for PES 2013, 2017 and 2021
  (`/avatar/<title>/<profile>.png`, same `public_stats` switch). PES 2017's
  layout is inferred from PES 2021's.
- Email confirmation mails a link and a six-digit code (an HMAC of the account,
  the address and a 15-minute window, good for 15 to 30 minutes, five wrong
  guesses per account then a wait); a password reset mails a one-hour link.
  Both need `[email]` with a `token_secret`. The login form takes a username
  or an email address.

## Signup approval, continent lobbies and the server's words

All three are off by default.

- `[web] signup_approval = true`: a new account is `pending` and every login
  is refused (the panel says it waits for approval) until an administrator
  approves it on its account page; Reject deletes it.
- `[web] registration = "open" | "invite" | "closed"` (names chosen; default
  `open`; anything else is read as `closed`): `invite` asks the registration
  form for a code made on `/admin/invites` (days valid, how many; single use,
  spent by the statement that checks it and given back when the account is
  refused, dashes and case ignored); `closed` takes no registration at all: `/register` shows "Registration is
  closed", its POST creates nothing and the "Register" link is not shown.
  Accounts then come from `/admin/accounts/new` (below, "Creating an
  account").
  The panel's registration and login are also limited per address (a burst of
  5 registrations and 10 logins, refilled slowly), a lockout per username after
  repeated failures, and an hourly cap of new accounts per address
  (`AccountCreation`). A game login that creates an account on first use (PES 2013's Konami
  ID, the CD key titles) is a separate path, gated by `[auth] mode`, not by
  `registration`: in `registered` mode it creates nothing.
  The game-file downloads are limited per address too: a burst of 24, then one
  every 5 s, since a player with several games downloads one zip per game. A
  game connection whose peer stops reading is closed after 60 s. The systemd
  unit sets `LimitNOFILE=65536`; a container needs its own open-file limit
  (`docs/load-testing.md`, "Binding limits").
- A lobby's `continents` (`AF`, `AN`, `AS`, `EU`, `NA`, `OC`, `SA`) with
  `[geoip] database`, a table of `first,last,continent` lines: a player the
  table places on another continent is refused as though the lobby were full
  (PES6 `0x4203 fffffe09 01`); one it does not place is let in.
- `[messages]` puts the lines the server writes into chat (the date line, the
  roster mismatch, the lag-out codes) and the maintenance notice in the
  operator's words.

## `[auth] mode`: open or registered

`[auth] mode = "open" | "registered"` (default `open`). In `open`, a login with
a credential no account holds creates an account. In `registered`, it is
refused and creates none: every account is made on the panel (`/account`), and
the game only logs in. The panel shows a title's link form only when the
deployment serves that title. The refusal codes are CHOSEN unless marked READ;
no capture shows a live Konami server refusing these logins.

| Title | Credential | In registered mode | How a player links it |
|---|---|---|---|
| PES4, WE8 | A pairing code, no login | The pairing service pairs only a code the panel issued to a signed-in player (`/pes4`); a hand-typed code gets `PAIR1 error unknown code` and pairs nobody | Host or join on the panel's PES4 page |
| PES5, WE9, WE9 LE | Login digest of the CD key, username and game password (`0x3003`) | An unknown digest is answered `0x3004` `ffffff10` (CHOSEN); no account is created | CD key on `/account`; the digest is stored with it |
| PES6 | The same digest; the download carries a key the panel issued when the account linked none (`/account/pes6-key/reset` replaces it) | The same refusal | Nothing to link; or a CD key of the player's own on `/account` |
| WE2007 | The same digest | The same refusal | CD key on `/account` |
| PES 2008 | CD key or account token in `0x3003` (the download writes the token in the key's place) | A key no account linked is answered `0x3004` `ffffff10` as a five-byte status (CHOSEN); no account is created. OBSERVED 2026-10-25 on a retail client: the key is the first 32 bytes of the decrypted body; a linked key reached the player file screen as the panel account, an unlinked one showed "An error occurred during verification." | PES 2008 CD key on `/account` |
| PES 2009 | CD key in `0x3003`; Konami ID and MD5 of the game password on `auth.php` | `0x3003` refused as PES 2008's; `auth.php` answers `0` for an unknown ID, a wrong password or an unreadable request | PES 2009 CD key on `/account`; Konami ID is the panel username, password the game password shown there |
| PES 2010, 2011, 2012 | Konami ID and (2010) MD5 of the game password, (2011, 2012) the game password or its MD5, over `gameid_auth`; then the TCP login proves it holds the secret `gameid_auth` handed out | An unknown Konami ID gets `102` (2010) or `-102` (2011, 2012), the client's own refusal (READ for `-102`); a TCP login with no `gameid_auth` behind it is refused | Panel username and game password from `/account`, "Log in from the game" |
| PES 2013 | Konami ID and password over `gameid_auth`, then the same TCP proof | `-102`; no account created, whatever the ID's length | The same |
| PES 2014 | Konami ID over `gameid_auth`; the TCP `CMD_LOGIN` is tied to it | An unknown ID gets `-102`, including a two-character Login ID. A `CMD_LOGIN` no Konami ID check precedes is answered `ERR_REFUSED` (CHOSEN). OBSERVED 2026-10-25 on a retail client: an unlinked Login ID is refused and the client shows "An unexpected problem has occurred while communicating with the PES2014 server."; a panel username and game password typed as Login ID and KONAMI ID Password log in, create the user data and reach Quick Match Settings | The same |
| PES 2017 to PES 2021 | SteamID64, or a signed ticket for the linked SteamID64 | `[auth] steam_login`, below | Steam sign-in on `/account`; the downloaded files then also work without Steam |

A player whose panel account is banned is refused in either mode.

## Linked-only Steam login for PES 2015 to PES 2021

`[auth] steam_login = "open" | "linked" | "bound"` (default `open`, today's behaviour:
an unknown SteamID64 gets an account). With `linked`, a PES 2015, 2016, 2017,
2018, 2019, 2020 or PES 2021 login whose SteamID64 is not linked to a panel account is refused, on both
the HTTP `CMD_AUTH_STEAM` step (answered `ERR_REFUSED`, a chosen value no capture
confirms; the client shows its login failure) and the TCP `CMD_LOGIN`, and no
account is created. All seven share one gate, one HTTP `/auth/` step and one
TCP login chain, and a test covers each. A connection that has not logged in
under an id of its own is answered as nobody: the id of the last client to pass
the HTTP step is never lent to it. PES 2014 runs through the same chain but
names no Steam id, so this option does not apply to it: a PES 2014 login follows
`[auth] mode` and is tied to the Konami ID `gameid_auth` checked. Other titles keep following
`[auth] mode`. A player links the id on the panel through Steam OpenID, which does prove they own it.

Remaining risk (Steam ids): the id the game sends is still a claim. A copy that
does not run under Steam uses a non-Steam identity instead, which is checked
(next section). Validating the Steam
session ticket needs the game publisher's Web API key, which an operator
cannot get, so the server never checks the ticket. A modified client can claim
any linked id. The option stops strangers; it does not stop someone who knows
a tester's Steam id. For a closed test, use it together with
`[web] registration = "closed"` or `"invite"`.

## Signed login (PES 2017 to PES 2021 and FL27)

An id a player has linked, or registers through the browser, can be bound to
an Ed25519 public key made on the player's PC. Later logins carry a signed
ticket made with the private key, so the id is no longer only a claim. No secret
crosses the network. It is optional: a player with no key logs in as before.
The wire contract (key encoding, ticket layouts, endpoints, test vectors) is
the registration spec shipped with the client tools.

Modes of `[auth] steam_login`:

- `open` (default): an unknown id gets an account; a valid signed ticket for a
  bound id is accepted; a signed ticket that fails verification is refused.
- `linked`: an id not linked to a panel account is refused.
- `bound`: `linked`, and every login must carry a verified signed ticket
  (`NSID1` or `NSID2`) for its id. A plain claim is refused.

In every mode, once an id has an active bound key, a plain claim for that id is
refused until its owner removes the key. Ids with no key are unchanged. A refused
login is answered as a bad `NSID1` ticket is: `ERR_INVALID_TICKET`.

Ticket `NSID2` (CHOSEN, a contract with the client tools):

    NSID2:<steam id>:<unix seconds>:<nonce, 16 lowercase hex>:<signature, base64url>

The signature covers the text before the last colon. The server accepts it
when the time is within 300 seconds of its clock, the nonce was not accepted for
that id in the last 15 minutes, and a non-revoked key bound to the id verifies
the signature. A nonce is recorded only after the signature verifies. The ticket
goes in the `ticket` field as the `NSID1` one does, as text, hex or base64.

Ticket `NSID2B` is the first-use form for an id already linked on the panel.
The public key rides in the ticket, inside the signed bytes. The server binds it
when the id is linked, neither the id nor its account has an active key, the
signature verifies under the carried key, and the time and nonce rules hold.
The login then succeeds. Until the owner's first signed login, anyone who knows
a linked id could send the first `NSID2B` and bind their own key; the owner
removes a key on the panel at any time (CHOSEN, accepted).

Registration endpoints (on the panel host, JSON, no session; a client's hook or
launcher calls them for an id that is not linked yet; they link and bind in
one step):

- `POST /launcher/register/start` with `{"steam_id","public_key","title","client"}`
  answers `{"device_code","user_code","verify_url","expires_in":600,"interval":3}`.
  The pending request records the id and the key; nothing is bound yet. Errors:
  400 `{"error":"bad_request"}`, 409 `{"error":"already_bound"}` when the exact key
  is already bound to the id, 429 `{"error":"rate_limited","retry_after":30}`.
- The person opens `verify_url`, signs in to the panel, and proves the id with
  Steam. An id equal to the pending one is linked to the account and the key is
  bound; any other id marks the request denied.
- `POST /launcher/register/poll` with `{"device_code"}` answers
  `{"status":"pending"}`, `{"status":"bound","account":"<name>"}`,
  `{"status":"denied"}` or `{"status":"expired"}`. A code the server does not hold
  is answered expired (CHOSEN).
- `GET /launcher/status?steam_id=<id>` answers `{"registered":true|false}`: whether
  the id is linked to a panel account. `[launcher] status_endpoint = false` makes
  it 404.

Panel pages (PES 2017 to PES 2021 and FL27, each page says so):

- `/account/device?code=` shows the code, Steam ID, game and device of a pending
  request. A signed-in player confirms; the panel then runs the Steam OpenID
  sign-in used to link an id. If the id Steam proves equals the pending one, it
  is linked to the account and the key is bound; any other id, an id linked to
  another account, or a sixth active key marks the request denied. Without a
  signed-in session the page asks the player to sign in and open it again. With
  `[web] steam_verify` other than `openid` it says registration is not possible
  and points at the first-login route (`NSID2B`).
- `/account` has a "Signed login keys" card: device, Steam ID, added, last used,
  state, with Revoke per key and Reset all. A revoked key verifies nothing from
  that moment.

Limits (CHOSEN): start 10 an hour per address, poll one per 2 seconds per device
code, status 60 an hour per address. A request is open for 10 minutes. `title` is
informational, `client` at most 32 characters.

Storage (`[database]`, the identity database): `launcher_keys` holds one row per
bound key (account, Steam id, public key, client label, created, last used,
revoked), at most 5 active per account; `pending_registrations` holds a started
browser registration (device code, user code, Steam id, public key, status,
expiry). Revoked keys stay as rows and verify nothing.

## Non-Steam copies (PES 2015 to PES 2021)

A copy of the game that does not run under Steam reports whatever Steam id its
`steam_api` carries, often one shared by every copy, and an id the player picks
is spoofable. A player instead links their Steam account once, and the files
they download from `/account` play as that account with or without Steam. No
file is edited by hand. For every Steam title (PES 2015 to PES 2021) the zip's
`pes-dnshook.toml` carries two lines when the account has a linked Steam id:

    steam_id = "<the linked SteamID64>"
    steam_secret = "<64 hex digits>"

The secret is made per account on the first such download and kept in the
account table (`game_files_secrets`). Without a linked Steam id the zip has
neither line and the page says "Link your Steam account first". "Reset game
files secret" on `/account` replaces the secret; zips downloaded before stop
working (`BadMac`) and the player downloads again. Unlinking Steam also ends
the identity, since the secret only signs for the linked id.

The server accepts both for one Steam id: a real Steam ticket (anything not in
the signed format, handled as before) and the signed ticket, which must verify
against the secret of the account that has that id linked. Both resolve to the
same account and profile. A signed ticket for an id no account has linked is
refused and creates nothing, in open mode too.

Migration: identities issued by the earlier panel card (ids in the range
below, table `nonsteam_ids`) keep working unchanged for files already
installed; the panel no longer issues or shows them. A player who wants the
new behavior links Steam and downloads again.

How it is checked:

- The client hook (`tools/dnshook`) reports `steam_id` as the Steam id and
  replaces the bytes of the Steam session ticket with
  `NSID1:<id>:<unix seconds>:<nonce>:<HMAC-SHA256 of those with the secret>`.
- `/auth/steam` accepts a ticket in the signed format only if it verifies for
  the claimed id against the secret of the account with that id linked (an id
  in the earlier issued range, below, against the secret stored for it). A wrong secret, a
  missing or altered ticket, a ticket for another id, an id nobody was issued, or
  a banned account is refused with `ERR_INVALID_TICKET`, the same answer as any
  other refused login.
- The TCP `CMD_LOGIN` that follows names an issued-range id only if the HTTP
  step accepted it within the last 24 hours (`steam_login::ISSUED_TTL`) and the
  account still holds the identity. This applies in open mode too.

The earlier issued id range (CHOSEN): the top 32 bits are `0x07100001` (universe 7, individual,
desktop instance) and the account part is at least `0xC0000000`. Every SteamID64
a player holds has universe 1; Steam defines universes 0 to 4 and no player id
carries another. Universe 7 keeps the top bit clear, so the id fits a signed
64-bit integer. The games derive their player id from the low 32 bits
(`title_pid`); real Steam account numbers are far below `0xC0000000`, so an
issued id cannot collide with a Steam player's profile.

Replay resistance, graded:

- READ: the Steam login step sends nothing fresh from the server (the HTTP
  request comes before `CMD_GET_CHALLENGECODE`, and the challenge code is a
  server-chosen value the client does not echo in any field read so far), so the
  ticket carries the client's clock and a nonce.
- Time: the ticket's time must be within `[auth] nonsteam_window_secs` (default
  600) of the server's. A copied ticket is dead after that.
- Address: a nonce seen from one address is refused from any other, so a ticket
  copied off the wire cannot be used from elsewhere inside the window.
- Not covered: a replay from the same address inside the window, and an
  attacker on the path who relays the player's own request. A client may present
  the same ticket twice, so single-use would refuse honest retries. The TCP
  `CMD_LOGIN` carries no ticket and is bound to the HTTP step by id and time only
  (the TCP side does not see the peer address). Use TLS in front of the panel
  and the gate for anything beyond a closed test.
- The secret is stored in the clear in the account database, because the server
  needs it to check a MAC and the panel shows it back to its owner. A copied
  database exposes every secret; "New secret" retires one.

The hook replaces the ticket from both `GetAuthSessionTicket` and
`GetEncryptedAppTicket`, because which of them a title calls is not read for
every title (see `tools/dnshook/README.md`).

### Pairing only identical builds

`[access] compare_version_before_match = true` (default off) records the
`patch_version` and `dlc_version` each client sends in `CMD_LOGIN` (the game
version and Data Pack; also the Data Pack of `CMD_CHECK_CHEAT`) and refuses to
pair players whose reported versions differ, in quick match and when a room
takes part. A player who reported nothing is let through. It is separate from
`compare_checksum_before_match`, which compares the `CMD_CHECK_CHEAT` digests.
Whether two builds can play each other without a desync is not established; the
switch is for deployments that would rather refuse than risk it.

## One Steam id from two places (PES 2017 and PES 2021)

Many installs report the same default Steam id, so their players would
share one account. While an id is online, a login of the same id from a
different address is refused and its connection closed; a second connection
from the same address (the client opens several) is let in. The older session
is never touched. A player who changes network inside the idle window
(`limits.game_idle_secs`, default 120) is refused until the old connection
times out. `[access] replace_duplicate_login = true` turns the refusal off and
lets the newer login close the older session instead. What the client shows for
the refusal is not read yet: it reports a lost connection. Which titles should
turn it on is in `deploy/README.md` ("replace_duplicate_login per title"): it is
one flag for the whole server, and for a mixed deployment the answer is off.

## Mail from the server

The rooms page mails a player by profile name (case ignored, online or not):
a subject of up to 64 bytes and a text of up to 512, with no sender. It is
stored like any mail and delivered at once to a player online. A name no
stored profile, recorded match or online player has is refused on the page
("No player is called ...").

## Lobbies and the server name

`/admin/lobbies` lists each title's lobbies. Each can be renamed, its player
and room limits changed, or removed, and a lobby added; the change takes
effect at once and is kept in the database (`server_settings`) over the
configuration file at the next start. A lobby with anyone or any room in it
cannot be removed. A fixed-binary client picks a lobby by its place in the
list, so the World reads that place against the current list. The same page
sets the name the PES5/PES6 server list shows, also kept for the next start.

## Logins

`/admin/logins` lists the latest 200 logins of every title (account, the
address the connection came from, game, time; `login_log` in the database)
and every address more than one account logged in from in the last N days
(`?days=`, default 5), each with a button that bans the address as the IP bans
page does.

## Chat log

`Event::ChatLogged` is a World event, kept separate from the existing
`Event::ChatPosted` (still not stored - it describes live delivery, not a
durable fact) rather than widening it, so a log entry written before this
existed still deserializes unchanged. It carries what moderation needs that
delivery does not: a timestamp (`World::now`, the same clock every match is
dated from), the title as a string (`Title` carries no `serde` impl, and
giving it one for this alone would be a wider change than a log record
needs), the scope (lobby, room, group with its own id, or private with its
recipient), the lobby, sender profile and name, and the text. Lobby, room,
private and group chat all emit it now. `ChatScope::Group` carries a
`GroupId` (there is no lobby-wide audience to log a group line against, so
the group is what names its scope) rather than logging under the sender's
lobby; a sender who belongs to no group is not logged, since the line reaches
nobody but themself and there is nothing to scope it to. Storage stores the
group id in the same `to_profile` column a private line's recipient uses -
both are a plain `i32` with no foreign key on the column, and `scope` is what
a reader keys off to tell the two apart.

Retention is a row-age cutoff (`[chat] retention_secs` in `revoserver.toml`,
defaulting to `pes_storage_sqlite::DEFAULT_CHAT_RETENTION_SECS`, 30 days,
**chosen**: nothing in a capture or a reference establishes Konami's own
policy, since this is server-operator policy rather than protocol) applied by
`SqliteStorage::purge_chat_log`. A background task in `main.rs` calls it every
`[chat] purge_interval_secs` (default a day); see `docs/operations.md`'s
"Chat log retention" for the config shape and what a zero interval or an
empty database does to it.

The same task purges the login, disconnect and admin audit logs after
`[chat] other_logs_retention_secs` (default 180 days; zero keeps them).

## Audit log

Every admin action funnels through `WebApp::audit`, which writes `(when, who,
what, target, detail)` to `admin_audit_log`. "Who" is the admin's account id -
a session carries nothing else - not a display name. Best-effort: a
deployment with no database still takes every action, it just is not written
to the log, the same as every other storage-backed feature in this panel.

### As the PES5 client shows it (OBSERVED 2026-10-23, two clients)

A mute drops the muted player's lobby chat line: it appears on neither client and the sender gets no message. A kick shows "Connection to server lost." with no code. A banned account's login is answered `0x3004` `ffffff10` and shown as "An error occurred during verification." In maintenance mode a client already in the lobby stays, a new connection is closed, and the Network menu's Information shows the server name, its version and "<server name> is in maintenance mode. You can try to log in later when maintenance mode is over." Cup entrants are entered from the panel, since the client has no cup screen; a tie is decided when both players leave the result screen of a room match, and a penalty shootout winner takes the tie. Not yet observed on PES6: maintenance news and a panel cup.

## Cups

The second section of `/admin/cups`, "Panel-run knockout cups", runs knockout
cups for the PES5/PES6 titles (`pes_world::cup`).
Open a cup as a competition or a winners' cup, enter players by id or name,
and activate it: players are seeded by points, the bracket is the next power
of two, the top seeds take the byes and the rest are paired highest against
lowest. A recorded match between a pending tie's two players (either way
round, in a lobby that records matches) decides the tie, a draw going to the
tie's home player (chosen); a finished stage pairs the byes and the winners
first against last. A tie can be awarded by walkover, and a cup deleted in
any state (`CupAction::Delete`, `Event::CupDeleted`), which takes its medals
with it since medals are counted from the cups there are. A player is entered
by id or name only when stored as a PES5/PES6-family profile and of the same
title as the cup's other entrants (WE9 with PES5, WE2007 with PES6), since a
tie is decided by a match the two can only play in one game's lobby. The final's winner and
loser get a gold and a silver medal of the cup's kind, shown on the PES6
profile record (`0x4103` offsets 394/396 competition, 400/402 winners' cup,
inferred; zero where stats are hidden). Each change is stored as one row
(`cups` table) and restored at start. The in-game cup ranking page stays
empty until its layout is read.

### Competition menu cups

The first section of `/admin/cups`, "In-game Competition cups", lists the cups
the PES 6 Competition menu offers (PES 5 has no Competition menu) and
creates, edits, opens, closes and deletes them; the old address
`/admin/pes6-cups` redirects there. The set is kept in the
database (setting `pes6_cups`) and wins over the built-in starting set (ids
601 to 605, always open, with `[pes6_competition]` match times) at the next
start. A change is checked like the start-up path (`pes6_compe::validate`),
swapped in live, stored and written to the audit log (`pes6-cup-create`,
`-edit`, `-open`, `-close`, `-delete`). A rejected change shows the form again
and changes nothing.

Fields, the ones the client shows or the server enforces:

- Id 601 to 699, unique (PES 2013 cups on `/admin/events` cannot use them).
- Name, 1 to 63 ASCII characters, as the Join list and the detail show it.
- Places 2, 4, 8 or 16.
- Teams: three clubs picked at entry, or the entrant's own Master League team.
- Match time in minutes (5, 10, 15, 20, 25, 30), or the server's.
- Entry window: entries are taken from "Entry opens" up to "Entry closes".
- Match window: matches may be played in it. It is also the start and end the
  client's list and detail carry, so its own phase display follows it; empty
  means the current UTC day, as before (CHOSEN).
- Open: the master switch. Off, the cup is listed with an X and refuses every
  entry and every Play game request.

An entry outside the entry window, or to a closed or unknown cup, gets the
refusal the client already shows for a full competition (`0x9331` status -1).
Play game (`0x810a`, no body) is refused with status -1 (CHOSEN: no other code
for it is read) outside the match window of the cup the connection entered.
A cup with entrants cannot be deleted or have its id or places changed; close
it instead.

Seen on two retail PES6 clients (OBSERVED 2026-10-30):

- A cup created while the server ran is in the Join list with its name,
  "Number of Players 0/2" (2/2 in red once full) and the start and end of its
  match window as times of day; the detail shows its rules (Match Time 5 min.).
- A closed cup, and a cup outside both windows, show the X in the list and on
  the detail.
- Join on a closed cup (`0x9331` status -1): the dialog "Unable to join.".
- Two entrants of an open cup registered three clubs, paired through Play game
  and played a 5-minute match. The competition's standings (1 point, 1 draw
  each) and match record are on `/competitions/pes6/<id>` and the client's
  Match results screen.
- Play game outside the match window (`0x810b` status -1): "Cannot play game
  until start time.", back on the menu, no hang. The competition connection
  learns its cup from the squad answer to `0x8102` (before that fix Play was
  allowed outside the window).
- A match window already over: entering the cup shows "Competition ended."
  and Escape returns to Select server (the client's phase 8, from its own
  clock against the window).
- Not seen: the played and closing phases (the detail's two minutes bytes are
  unread).

## Groups

`/groups` is the player's page and `/admin/groups` the operator's. Both read
the World's published group list (refreshed about once a second) and send
`Command::PanelGroup`, so the group rules, the stored events and the member
lists pushed to online players are the ones a client's own action goes
through. A PES6 client can only join and leave a group, so the rest of its
management is here. The pages cover PES 6 and WE 2007 groups, PES 2011 to
PES 2013 communities and PES 2018 to PES 2021 clans, since they share one group
model; a group carries the title of its leader's account. Both pages say so in
an "Applies to" line, and the operator page has a Game select.

Player page, for the signed-in account:

- In no group: the groups of the account's title, each with Apply.
- Applicant: the group, with Withdraw application.
- Member: the member list and Leave. A leader with other members cannot leave
  (hand over or disband), as in the client.
- Leader: per member Hand over and Kick, per applicant Approve and Reject, and
  Disband. Hand over is direct: the new leader takes over at once, and the old
  leader becomes a recruiter (CHOSEN; the client's offer needs an answer
  screen the PES6 client does not show).

Only the group's leader can kick, hand over, decide or disband, and only on
their own group; anyone else gets 403. A player is in one group at a time, so
applying while in one is refused.

Operator page `/admin/groups` (admin accounts only) lists every group by title
with members, roles, online state and applicants. Rename, Disband and Remove
(a non-leader member) act on any group and are written to the audit log as
`group-rename`, `group-disband` and `group-remove-member`.

A removed or disbanded member's open client is sent an empty member list, and
the remaining members the new one. Seam: PES 2013's community ranking cache
(`pes2013_commu_stats`) learns members when the World next describes a
community to a client, so a panel change shows there after the next
community screen is opened.

## Stale competition entrants

The key-value titles' competitions (PES 2011 to PES 2013 cups, PES 2017
Competition > Online and the PES6 Competition cups) take a fixed number of
places, and a full cup turns every other player away. Three rules end a stuck
one:

- The idle rule, always on (CHOSEN, `QUALIFYING_IDLE_SECS`, six hours): a cup
  in qualifying with no entry, team or qualifying match for six hours is
  closed on its table if it is full and a match was played, and cancelled if it
  is full with nothing to rank or has no connected entrant.
- `[cups] entrant_expiry_hours`, off by default (the operator's policy, not
  Konami's): an entrant who has played no qualifying match that many hours after
  entering loses the place and is told the competition is over for them. Someone
  who has played one keeps their row. The freed place takes a new entrant, and a
  cup left with no entrant is forgotten. It is global (every title, every cup);
  there is no per-cup value. The clock is the World's and is not stored, so a
  restart gives everyone a fresh window.
- The panel's Reset on `/admin/competitions` cancels one cup at any time, and
  Close qualifying ends it on its table.

```toml
[cups]
entrant_expiry_hours = 48
```

## Seasons

With `[seasons] enabled = true` the PES5/PES6 titles play monthly seasons:
on the last day of each month at 23:58 UTC (chosen; the server keeps no time
zone) every player with a match or a disconnect that season is placed within
their title by points, then name, equal points sharing a place, and the row
(season, place, points, games, W, L, D, DC) goes into `season_history`. Their
counts then start again; rating and streaks carry over. Each match records the
season it was played in. The hall of fame gives places 1 to 6 of each season
7 minus the place (inferred); both are on the public `/seasons`.

## Backups and restore

Scheduled backups (`[backup]`), the manual `revoserver backup` command and the
restore runbook, with the reference deployment that turns them on, are in
`deploy/README.md` ("Backups and restore"); the reasoning is in
`docs/operations.md`.

## Public stats

With `[web] public_stats = true` the panel's port also answers a stats
service, as JSON and with no login or cookie (`crates/pes-server/src/web_public.rs`):

| Path | What |
|---|---|
| `/stats` | Every lobby: type (`open`, `noStats` or the divisions it admits), `showMatches`, `checkRosterHash`, players, rooms with owner and players, the last ten lobby chat lines, and, where the lobby shows matches, each match in progress (room, time played, score, team ids, clock, state, both sides captain first) |
| `/profiles?offset=&limit=` | Profiles by name, thirty a page by default |
| `/profiles/<id or name>` | Rank, points, division, favourites, disconnects, play time, games, wins, draws, losses, goals, streaks, win percentage, goal averages |
| `/users/online` | Who is online and where |
| `/matches/history` | Finished matches, newest first, through the whole history: `?page=` (from 0), `?limit=` (1 to 100, default 100), `?title=`, `?player=`. Carries `hasMore`, and `total` when nothing narrows the list. Each result has its mode (`ranked` or `friendly`), the seconds since full time and, where the title's report names them, the scorers |
| `/seasons` | Every closed season's places, and the hall of fame |
| `/matches/live` | Matches being played now, newest kick-off first, paged (`?page=` from 0, `?limit=` 1 to 100, default 25, `?title=`): game, lobby, room, mode (`ranked` or `friendly`), platform, both sides' players and teams, the score, the clock byte and the seconds played. A lobby with `show_matches = false` lists none |
| `/status` | Health (`ok`, `degraded`, `starting`), uptime, build, players online and the peak since the last restart, matches in progress, players waiting in the queue (total and by title), relays up of configured (game relay, UDP relay, TURN, STUN, with their kinds and state) |
| `/leaderboard.json` | The leaderboard as rows, each title's players by rank: `?title=`, `?division=` (a PES5/PES6 name `A`, `3B`, `3A`, `2`, `1`, or a key-value division number), `?country=`, `?group=`, `?view=alltime`, `?page=` and `?limit=` (1 to 100, default 25). Each row has rank, title, profile, name, the account's country code and flag, points, division, W/D/L and disconnects; `total` and `hasMore` |
| `/transfers/recent` | Master League Online signings and releases (PES 2011 to PES 2014), newest first, paged, `?type=signing` or `release`, `?title=`: when, game, type, player, positions (always `null`, see below), club, fee and its unit (`funds`, or `capacity` for PES 2014). `window` has the current signing window, the seconds left in it, the limit per club, the signings used and the clubs closest to the limit. 404 when no Master League title is served |
| `/query?cmd=` | Plain text for older widgets: `getNumPlayers` (the count), `getLobbyList` (`index\|type\|name\|players` per lobby), `getPlayerList` with an optional `&lobby=index` (`index\|profile\|name\|group\|group name\|rating\|division` per player) |

The same switch serves public pages: `/live` (lobbies, rooms, lobby chat),
`/matches` (finished matches, 25 a page, with Newer and Older links), `/live/matches` (matches in play, paged), `/standings` (Pos, Player,
Points, W/D/L, DC, % = W/(W+D+L+DC), equal points sharing a place) and
`/player/<id>`. The first news item on `/admin/announcements` is shown on
each as a banner; a title starting `[warning]` or `[urgent]` sets its level,
anything else is information.

Each title ranks its own players, as the World does
(`pes_world::records::ranking_pool`: WE9 and WE9 LE with PES5, WE2007 with
PES6). A profile belongs to the title it was last played on
(`profile_titles`); one with no such tag is in no ranking. Every path, page
or JSON, takes `?title=<id>` (any id of the pool) to show one title, and the
pages carry a link per title. `/standings` without it is one table per
title. Points are the title's own: the PES5/PES6 0 to 1000 scale, equal
points sharing a place (inferred), for the fixed-binary titles; league points
(3 a win, 1 a draw) for the key-value titles, ranked by the World's own order
(points, goal difference, goals, profile id), one place each, which is what
their in-game boards give. A rank on `/player/<id>` and `/profiles/<id>` is
the place in the profile's own title (`null` when it is in none), and both
name the title. `/stats` and `/users/online` give each lobby's and player's
ranking title as `title` and the game itself as `game`, and `/stats` counts
players by title. `/matches` and `/matches/history` name each match's title
(its home player's, or failing that its away player's).

A PES 2017 or PES 2021 profile has no `profiles` row, so its name is the one
its latest stored match recorded; one with neither is shown as `Profile <id>`
(chosen), never as an empty name. The computer's side of a match against it
is `COM` (chosen).

A finished match is shown with its mode (`ranked` is the record's own flag; a
Friendly Match room's results are `friendly`), the time since full time and,
where the title's goal report names the scorer, the scorers with the match
clock byte read as minutes (INFERRED). Only PES 2009 reports scorers; assists
and bookings are held by no record, so no title shows them. A live match's mode
is its lobby's `ranked` flag (INFERRED: the room's own ranking is decided when
the match ends) and its platform is `PC` for every title (**chosen**: no other
platform is played). Paging a list narrowed by `?title=` or `?player=` reads at
most 5,000 stored matches (**chosen**), so a page past that is empty.

### The community pages

The same switch serves the pages around the stats. Every one is server
rendered, light and dark, and shows names and results only.

| Page | What |
|---|---|
| `/` | The home page: the status block, then matches in play, finished matches, a leaderboard preview per title (the first three) and, where a Master League title is served, the transfer centre, each with a View all link. With the switch off `/` is the panel's redirect, as before |
| `/leaderboard` | One title's ranked players paged, or every title's top ten; filters for division and country; the country's flag and code beside the name |
| `/transfers` | The Master League transfer centre: the signing window with its countdown, the clubs with signings used, and the feed of signings and releases |
| `/rules`, `/faq`, `/support` | The operator's text, edited on `/admin/site`. `/rules` shows the old `[rules]` and `[faq]` news items while no rules text is stored |

**Leaderboard.** The country is the account's site-side code (see "The
player's own pages"); a profile whose account set none shows no flag. Points
are the title's own scale, as on `/standings`. Division is the PES5/PES6 name
for the points-scale titles and the stored division number (1 is the top) for
the key-value ones.

**Transfer centre.** READ from `pes_era_keyvalue::pes2013_ml`: a club keeps its
last 30 trades (when, signed or sold, player id, price) and may sign
`WEEKLY_SIGNINGS` (10) players in a window; the window is Monday 00:00 UTC to
the next Monday, and PES 2011 to PES 2014 share that rule. PES 2014 prices a
signing in capacity points, not funds. Player names come from the install each
title's `game_dir` names, else `Player <id>`. Positions are not read for any
Master League player, so that column is empty (seam). The feed reads every
club of the served titles on each request and only goes back as far as the
clubs' last 30 trades.

**Hook target name.** The `to` of each entry in the downloaded
`pes-dnshook.toml` is a host name when the server has one: `advertise_host`
(top level, default empty), else the host of `[web] public_url` when that is a
DNS name (not an IP literal, not `localhost`), else `advertise_ip`, so a
deployment with neither behaves as before. The hook looks the name up when the
game does, so moving the server needs only a DNS change. The address stays
wherever a name cannot work: the Direct IP text for PES5 and WE9 (the game's
field takes digits), anything in protocol bytes, the relay, TURN and STUN
settings, the hosts-file lines, PES4 pairing, and an entry that strips TLS but
moves no ports (the hook learns a name's addresses only for entries that move
ports, and PES 2013's login URLs name the server by address).

**Connect.** `/connect` and `/connect/<title>` redirect to `/login`; the only
way to connect is the DLL and `pes-dnshook.toml` zip on the logged-in account
page. Under it a collapsed "Alternative: hosts file (unsupported)" section
shows per served title the hosts-file lines (`advertise_ip`, then the host
names from `client_config::hook_plan`, the plan the downloadable
`pes-dnshook.toml` is made from) and which titles need the DLL anyway, from
`docs/networking.md` ("Still needs the hook"): a moved port, TLS stripped
(PES 2009, and PES 2010 to PES 2014 unless `asset_port = 80`), a
`[[cd_keys]]` registry answer, a non-Steam login (PES 2015 to PES 2021). No
title was run with only a hosts file. PES5, WE9 and WE9 LE have no host name
and are not listed. There are no generated scripts.

### Site pages

`/admin/site` (admin only) edits `/rules`, `/faq` and `/support` and an
optional community link. A blank line starts a paragraph; `# ` and `## `
start a heading; lines starting `- ` are a list; `**bold**` and
`[label](https://link)` work; anything else, including HTML, is shown as text.
A link must be `http` or `https` and have no spaces or quotes, or it stays
text. Each page holds up to 20,000 characters, the link 200 and its label 30.
The community link is added to the public menu. The texts are `site.*` entries
in the server settings, written through the World's event log like the other
panel settings, and every save is in the audit log as `site-pages`.

`/status` is not narrowed by `?title=`. `degraded` means the World has not
published for ten seconds or a configured endpoint is down; `starting` is the
time before its first publish. The same figures head `/live`. The build is the
crate version and, when known, the commit at build time (or `PES_BUILD_ID`).
Matches in progress counts every lobby, including one that hides its matches.

A lobby with `show_matches = false` lists no matches. No address, account or
admin-only detail is ever included. The live part is refreshed from the game
World once a second.

## What this does not do

- **Players cannot report a chat line yet.** The chat log is read-only
  moderation surface; there is no in-game report action to file into it. See
  the module doc in `crates/pes-server/src/web.rs`.
- **An IP pin does not survive a restart** (above; **chosen**, not a gap -
  see "Runtime IP bans").
- Every action above is protected by `require_admin` and the existing CSRF
  check (`WebApp::csrf_ok`), the same as every other admin POST in this panel.
