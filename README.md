<p align="center">
  <img src="img/logo.svg" width="120" alt="RevoServer logo">
</p>

<h1 align="center">RevoServer</h1>

<p align="center">
  <b>Play Pro Evolution Soccer and Winning Eleven online again.</b><br>
  An open-source lobby server for the retired Konami services, in Rust: one fast, lean process for every PES that ever went online.
</p>

<p align="center">
  <a href="https://github.com/lazanet/revo-server/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/lazanet/revo-server/ci.yml?branch=main&label=CI"></a>
  <a href="https://github.com/lazanet/revo-server/actions/workflows/release.yml"><img alt="Build artifacts" src="https://img.shields.io/badge/build-artifacts-informational"></a>
  <a href="LICENSE"><img alt="License: AGPL v3" src="https://img.shields.io/badge/license-AGPL--3.0--or--later-blue.svg"></a>
</p>

<p align="center">
  <a href="#supported-games">Games</a> ·
  <a href="#player-quick-start">Player quick start</a> ·
  <a href="#server-quick-start">Server quick start</a> ·
  <a href="#what-it-does">What it does</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="docs/">Docs</a> ·
  <a href="#license">License</a>
</p>

<p align="center">
  <img src="img/pes2013.jpg" alt="Two PES 2013 clients in the same online match through RevoServer">
  <br><sub>Two retail PES 2013 clients in one online match through this server.</sub>
</p>

You run it on your own machine or host, create accounts on its web panel, and
your players download a small set of game files from the panel and start their
game.

## Supported games

| Title | Rooms | Quick match | Rankings | Friends and mail | Status |
|---|:-:|:-:|:-:|:-:|:-:|
| **[PES4 / WE8](docs/titles.md#pes4-and-we8)** | ✅ | ➖ | ➖ | ➖ | ✅ |
| **[PES5](docs/titles.md#pes5-we9-and-we9-le)** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **[WE9 / WE9 LE](docs/titles.md#pes5-we9-and-we9-le)** | 🧪 | 🧪 | 🧪 | 🧪 | 🧪 |
| **[PES6](docs/titles.md#pes6-and-we2007)** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **[WE2007](docs/titles.md#pes6-and-we2007)** | 🧪 | 🧪 | 🧪 | 🧪 | 🧪 |
| **[PES 2008](docs/titles.md#pes-2008)** | ✅ | ✅ | ✅ | ➖ | ✅ |
| **[PES 2009](docs/titles.md#pes-2009)** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **[PES 2010](docs/titles.md#pes-2010)** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **[PES 2011](docs/titles.md#pes-2011)** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **[PES 2012](docs/titles.md#pes-2012)** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **[PES 2013](docs/titles.md#pes-2013)** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **[PES 2014](docs/titles.md#pes-2014)** | ✅ | ✅ | ✅ | ➖ | ✅ |
| **[PES 2015](docs/titles.md#pes-2015-and-pes-2016)** | ✅ | ✅ | ✅ | ➖ | ✅ |
| **[PES 2016](docs/titles.md#pes-2015-and-pes-2016)** | ✅ | ✅ | ✅ | ➖ | ✅ |
| **[PES 2017](docs/titles.md#pes-2017)** | ✅ | ✅ | ✅ | ➖ | ✅ |
| **[PES 2018](docs/titles.md#pes-2018)** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **[PES 2019](docs/titles.md#pes-2019)** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **[PES 2020](docs/titles.md#pes-2020)** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **[PES 2021](docs/titles.md#pes-2021)** | ✅ | ✅ | ✅ | ✅ | ✅ |

<sub>✅ tested with a retail game client · 🟡 partly tested · 🧪 built and covered by automated tests, but no retail client has run it · ➖ the game has no such feature · ❔ unknown. Cells follow [docs/coverage.md](docs/coverage.md), as of 2026-11-02.<br>

Extras beyond the columns, such as communities, cups, divisions, clans, co-op and myClub, are listed per title in [docs/titles.md](docs/titles.md), with what each client did and what is still open. FL27, a total conversion built on PES 2021, is covered in [docs/fl27-online.md](docs/fl27-online.md).</sub>

## Player quick start

1. **Register** on the server's web panel (`/register`) and log in. If
   registration is by invite, enter the code the operator gave you (an
   invite link fills it in). If registration is closed, the operator gives
   you a username and password. The account page asks for your country.
2. **Link your game** on the account page, under "Link your games" and
   "Log in from the game":
   - PES 2015 to PES 2021: use "Sign in through Steam", or enter your Steam
     profile link or SteamID64 and press "Link". Link it once: the
     downloaded files then play as that Steam account with or without Steam
     ([details](docs/admin.md#non-steam-copies-pes-2015-to-pes-2021)).
     For PES 2017 to PES 2021 and FL27 the account page also lists the signing
     keys your devices registered, with Revoke and Reset all
     ([details](docs/admin.md#signed-login-pes-2017-to-pes-2021-and-fl27)).
   - PES5 and the other games in the "CD keys" card: pick the game under "Add
     a new key" and enter your CD key (several accounts may share one key).
     The card lists your keys above it, each with Reset or Remove. PES6 and
     PES 2008 need none: their downloads carry a private key issued to your
     account (a key of your own replaces it).
   - PES5 to PES 2014 (WE9, WE9 LE and WE2007 included): log in from the game
     with the panel username and the game password shown under "Log in from
     the game" ("New password" replaces it).
3. **Download your game's files:** click your game's button ("PES 2013",
   "PES 2021", ...) on the account page and extract the zip into the folder
   with the game's `.exe` (PES 4 has its own "Download PES4 files" button on
   the Get Playing page). It holds `dinput8.dll`, `pes-dnshook.toml` and a
   `README.txt`; for PES 2015 and later, `pes-dnshook.toml` already carries
   your linked Steam id and a secret, so there is nothing to edit. PES5, WE9 and WE9 LE also type the server's address into the
   game's Direct IP screen. [More](docs/players.md).
4. **Start the game** and go online.

If the operator runs the server in registered mode, a login you have not
linked is refused.

## Server quick start

1. **Download** the release for your system from the
   [Releases page](https://github.com/lazanet/revo-server/releases):
   `revoserver-<tag>-linux-x86_64.tar.gz` or `revoserver-<tag>-windows-x86_64.zip`.
   Unpack it, and unpack `pes-dnshook-<tag>-windows.zip` beside it. Or build
   from source, see [Building from source](#building-from-source).
2. **Configure.** Copy `revoserver.example.toml` (in a source checkout, the
   `revoserver.toml` at the repository root) to `revoserver.toml` and set
   `advertise_ip` to the address your players' games can reach. Delete the
   titles you do not serve. With a `[web] public_url` that is a DNS name (or
   an explicit `advertise_host`), the `pes-dnshook.toml` your players download
   points at that name instead of the address.

   <details>
   <summary>A minimal config: PES6 and PES 2013 with the panel on port 8090</summary>

   ```toml
   # The address your players' games can reach this server at.
   advertise_ip = "203.0.113.7"
   database = "pes.db"
   # PES 2013 discovery. Its client uses port 80; the game files move it here.
   http_port = 8080

   [web]
   port = 8090
   # The game-files DLLs, from the pes-dnshook download on the Releases page.
   hook_dll_x86 = "x86/dinput8.dll"
   hook_dll_x64 = "x64/dinput8.dll"

   [[titles]]
   title = "pes6"

   [[titles]]
   title = "pes2013"
   ```

   Every title and option is in [docs/setup.md](docs/setup.md), which also has
   how to turn a title off (`enabled = false`; the panel then stops naming it) and
   a deploy checklist (ports to open, admin, backups, upgrades).
   </details>
3. **Create the first admin and run:**

   ```sh
   PES_ADMIN_PASSWORD=something-long ./revoserver --create-admin root --config revoserver.toml
   ./revoserver --config revoserver.toml
   ```

   On Windows run `revoserver.exe` the same way. Open the title ports on your
   firewall (list in [docs/setup.md](docs/setup.md)).
4. **Open the panel** at `http://<your address>:8080/` (the `[web] port` of the
   example config; 8090 in the minimal config above) and log in as the admin.
   Players register there, or with `[web] registration = "closed"` you create
   their accounts on `/admin/accounts/new`.

Every title is served on the gate port its client dials. PES 2015 and PES 2016
share 15800, and PES 2017 to PES 2021 share 10000; one listener each tells the
titles apart per connection ([docs/networking.md](docs/networking.md)), so those
games need no port move from the hook. With `http_port = 80` and
`asset_port = 80` every title's HTTP is one listener on port 80. Account, menu,
lobby and chat are four ports that every title can be given: each listener
serves a connection as the title its first frame (the framing key and body
format) or its gate connection names, so all 19 titles are 20 TCP ports
instead of about 80 (the table is in [docs/networking.md](docs/networking.md)).

More: [docs/setup.md](docs/setup.md) (every title and option),
[deploy/README.md](deploy/README.md) (container and reverse proxy),
[docs/admin.md](docs/admin.md) (the admin panel).

By default any login a game presents is accepted and given an account. An
operator can set `[auth]` `mode = "registered"` instead, and then a login that
no panel account has linked is refused and creates no account
([details](docs/admin.md#auth-mode-open-or-registered)).

## What it does

- **One process, many games.** Titles run side by side on their own ports and never see each other's players. State survives restarts in SQLite.
- **Accounts and web panel.** Sign-up (open, invite-only or admin-created), game linking, per-game file downloads, and an admin section for bans, mutes, news and match corrections. [Guide](docs/admin.md).
- **Lobbies and rooms, quick match, rankings.** Per title, where the game has them: room lists with passwords, chat and invitations, pairing, ratings, divisions, match history, weekly and overall rankings.
- **Friends, mail, communities, clans, cups.** Which of these exist, and how far each was played on a retail client, differs per title; [docs/titles.md](docs/titles.md) and [docs/coverage.md](docs/coverage.md) list them.
- **myClub and Master League Online.** Club, squad and transfer handling for the titles that have them (myClub in PES 2015 to PES 2021, Master League Online in PES 2011 to PES 2014), with card data read from your own install, or from the few small files `revoserver --extract-gamedata` copies out of it (under 2 MB a title) for a server that cannot hold the install. A PES 2013 Online Record's last five teams and PES 2017's Manager Info skills are built and not yet checked on a client.
- **Relay for NAT.** An optional UDP relay, STUN responder and game relay carry match traffic for players who cannot forward ports ([docs/networking.md](docs/networking.md), [docs/operations.md](docs/operations.md)).
- **Live Update.** PES 2019, PES 2020 and PES 2021 clients download the player data package the operator puts in a folder, once per new package.
- **Small and steady.** A PES 2013 lobby of 500 players held about 39 MB in a load test, a connection that stops reading is closed after 60 s, the panel limits downloads per address (a burst of 24, then one per 5 s), and the shared-port title identification is stored in the database so a restart does not lose it ([docs/load-testing.md](docs/load-testing.md)).
- **Panel details.** Registration modes open, invite and closed, with invite codes on `/admin/invites`; a country picker; the hook file names the server by host name when it has one; a public credits page.
- **Public stats pages.** Leaderboards with country flags, live lobbies, rooms, standings and profiles with no login, also as JSON.

## Screenshots

Each title is two retail clients in the same online match
through this server. Expand a title for its hero shot and the step-by-step
screens.

<details>
<summary><b>PES4</b></summary>

![Two PES4 clients in the same online match](img/pes4.jpg)

<blockquote>

<details>
<summary>PES4: every step, from the panel's lobby to the final whistle</summary>

| | |
|-|-|
| ![Panel, host waiting](img/pes4/panel-lobby.jpg) | The panel's PES4 page after Host: role and code, Leave, the waiting list. PES4 itself is started as usual. |
| ![Panel, joiner](img/pes4/panel-joiner.jpg) | The joiner's page: role, the same code, and where to point Direct IP. |
| ![Panel, host after the join](img/pes4/panel-seat.jpg) | The host's page once someone joined. The game files carry the seat, so PES4 finds the match on its own. |
| ![Mode select](img/pes4/main-menu.jpg) | Mode select on both clients. |
| ![Online](img/pes4/online-menu.jpg) | Online: Host or Client. |
| ![Host settings](img/pes4/host-settings.jpg) | The host's match settings. |
| ![Host waiting, client list](img/pes4/host-and-client.jpg) | The host waits; the joiner's Client screen. |
| ![Direct IP](img/pes4/direct-ip.jpg) | Direct IP, pointed at the relay's address by the game files. |
| ![Challenge](img/pes4/challenge.jpg) | The joiner challenges. |
| ![Request](img/pes4/request.jpg) | The request reaches the host through the relay. |
| ![Team select](img/pes4/team-select.jpg) | Team select on both. |
| ![Refused challenge](img/pes4/refused.jpg) | A challenge the host declined: the joiner is told, the host keeps waiting. |
| ![Both clients in the match](img/pes4/panel-match.jpg) | Both clients, started from the panel, in the same match through the relay. |
| ![Session chat](img/pes4/chat.jpg) | Session chat (F10) at half time, both ways. |
| ![Result](img/pes4/result.jpg) | The same result on both after extra time and penalties. |
| ![Disconnected](img/pes4/disconnected.jpg) | The joiner's game closed mid-match: the host's message some 30 s later. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES5</b></summary>

![Two PES5 clients in the same online match](img/pes5.jpg)

<blockquote>

<details>
<summary>PES5: lobby, room, match, friends, mail and rankings</summary>

| | |
|-|-|
| ![Main menu](img/pes5/main-menu.jpg) | Main menu on both clients. |
| ![Network menu](img/pes5/network-menu.jpg) | The Network menu, with Quick Match. |
| ![Quick Match](img/pes5/quick-match.jpg) | Quick Match: Play game, Game settings. |
| ![Lobby](img/pes5/lobby.jpg) | Both players in Lobby 1. |
| ![Room list](img/pes5/room-list.jpg) | A match room, and the other player's room list. |
| ![Challenge](img/pes5/challenge.jpg) | The challenge and its reply. |
| ![Penalties](img/pes5/penalties.jpg) | A penalty shootout, in sync on both. |
| ![News](img/pes5/news.jpg) | The server's notice after Network. |
| ![Lobby chat](img/pes5/lobby-chat.jpg) | A lobby line from the other client. |
| ![Room chat](img/pes5/room-chat.jpg) | Room chat during the general settings. |
| ![Challenge rank](img/pes5/challenge-rank.jpg) | The challenger's record, rank included. |
| ![Friend offer](img/pes5/friend-offer.jpg) | A friend offer made in the room. |
| ![Friend list](img/pes5/friend-list.jpg) | The friend, listed after a new login. |
| ![Friend status](img/pes5/friend-status.jpg) | A friend's status: Match Lobby, Lobby 1. |
| ![Blocked players](img/pes5/blocked.jpg) | A blocked player. |
| ![Player search](img/pes5/player-search.jpg) | A search hit with its status. |
| ![Inbox](img/pes5/mail-inbox.jpg) | A mail from the other player. |
| ![Outbox](img/pes5/mail-outbox.jpg) | Sent mail in the Outbox. |
| ![Overall Rankings](img/pes5/ranking.jpg) | Overall Rankings. |
| ![Forecast](img/pes5/ranking-forecast.jpg) | The promotion/relegation forecast and its boundary. |
| ![Room password prompt](img/pes5/room-password-prompt.jpg) | A locked room in the list, and the challenger asked for its password. |
| ![Wrong room password](img/pes5/room-password-refused.jpg) | The wrong password refused; the owner still waits. |
| ![Right room password](img/pes5/room-password-joined.jpg) | The right password: both in General Settings. |
| ![Quick Match cancel](img/pes5/quick-match-cancel.jpg) | Quick Match: searching, and the menu after the cancel. |
| ![Partner left setup](img/pes5/quick-match-partner-left.jpg) | Select team on both, then "has completed a match." on the client whose partner closed. |
| ![Muted chat](img/pes5/admin-mute-chat-dropped.jpg) | A muted player's chat line: dropped, shown on neither client. |
| ![Kicked](img/pes5/admin-kick-connection-lost.jpg) | An admin kick: "Connection to server lost." on the kicked client, the lobby list one shorter on the other. |
| ![Banned login](img/pes5/admin-ban-login-refused.jpg) | A banned account's login: "An error occurred during verification." |
| ![Maintenance news](img/pes5/admin-maintenance-news.jpg) | Information while maintenance is on. |
| ![Maintenance refusal](img/pes5/admin-maintenance-connection-lost.jpg) | A new connection in maintenance: "Connection to server lost."; the client already in the lobby stays. |
| ![Panel cup match](img/pes5/admin-cup-match-in-play.jpg) | A room match deciding a panel cup tie, in play on both. |
| ![Panel cup result](img/pes5/admin-cup-match-result.jpg) | The result screen after the penalty shootout; the cup then shows the tie won by the first team. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES6</b></summary>

![Two PES6 clients in the same online match](img/pes6.jpg)

<blockquote>

<details>
<summary>PES6: login, lobby and rankings</summary>

| | |
|-|-|
| ![Main menu](img/pes6/main-menu.jpg) | The main menu. |
| ![Notice](img/pes6/notice.jpg) | This server's notice. |
| ![Profile](img/pes6/profile.jpg) | The player file: rating, points and division from the server. |
| ![Lobby](img/pes6/lobby.jpg) | Lobby 1. |
| ![Lobby with an issued key](img/pes6/issued-key-lobby.jpg) | Lobby 1 for a player with no CD key: the download carried the key the panel issued, the game accepted it and logged in as that account. |
| ![View data](img/pes6/view-data.jpg) | View data: profile, results, friends, messages, ranking. |
| ![Overall Rankings](img/pes6/overall-rankings.jpg) | Overall Rankings, PES6 players only. |
| ![Player profile](img/pes6/player-profile.jpg) | A player's profile. |
| ![Weekly Rankings](img/pes6/weekly-rankings.jpg) | Weekly Rankings. |
| ![Friend List](img/pes6/friend-list.jpg) | A friend's server, lobby and room. |
| ![Outbox](img/pes6/outbox.jpg) | Sent mail in the Outbox. |
| ![Friend offer declined](img/pes6/friend-declined.jpg) | A declined friend offer, on the asker's screen. |
| ![Competition lobby](img/pes6/competition-registered.jpg) | A Competition entered, three clubs registered. |
| ![Competition match](img/pes6/competition-match.jpg) | Two entrants paired by Play game. |
| ![Competition result](img/pes6/competition-result.jpg) | The qualifying match's result, ratings moved. |
| ![Panel-made cup](img/pes6/competition-panel-cup.jpg) | A cup made on the in-game section of /admin/cups in the client's Join list: an open cup, a closed cup and one outside its windows with the X. |
| ![Competition ranking](img/pes6/competition-ranking.jpg) | The competition's ranking. |
| ![Competition match results](img/pes6/competition-match-results.jpg) | Match results. |
| ![Competition in match](img/pes6/competition-in-match.jpg) | Both clients in a Competition match, the first minutes. |
| ![Competition full time](img/pes6/competition-reports-result.jpg) | Full time, 1-0, ratings moved. |
| ![Master League Cup](img/pes6/competition-master-league-cup.jpg) | The Master League Cup in the Join list, open to the entered profile. |
| ![Load Master League Data](img/pes6/master-league-no-data.jpg) | Join opens Load Master League Data; a client with no Master League save shows 35 empty slots. |
| ![Cup match time](img/pes6/cup-match-time-5.jpg) | Competition > Join, a cup's detail: "Match Time 5 min." from the detail's minutes byte. |
| ![Cup match result](img/pes6/competition-second-match-result.jpg) | A second Two-Player Cup match at full time on both clients, result and ratings. |
| ![Player search](img/pes6/player-search.jpg) | View data > Player search: a name found. |
| ![Wrong room password](img/pes6/room-password-incorrect.jpg) | A locked room, the wrong password. |
| ![Renamed room](img/pes6/room-renamed.jpg) | Room Management: the owner's new room name. |
| ![Owner handover](img/pes6/owner-handover.jpg) | Owner replacement: the owner marker moved to the other player. |
| ![Participation cancelled](img/pes6/owner-removed-participation.jpg) | The owner cancelled the other player's participation. |
| ![Quick Match search](img/pes6/quick-match-searching.jpg) | Quick Match: searching for an opponent. |
| ![Block prompt](img/pes6/block-chat-prompt.jpg) | A profile's Block Chat prompt. |
| ![Blocked in the room](img/pes6/blocked-in-room.jpg) | The blocked player's marker turned red. |
| ![Block Chat list](img/pes6/block-chat-list.jpg) | View data > Block Chat: the blocked player, 1/20. |
| ![Group created](img/pes6/group-created.jpg) | A group created from the lobby. |
| ![Group board post](img/pes6/group-board-post.jpg) | A message posted to the group's board. |
| ![Group search](img/pes6/group-search.jpg) | Group Search finding the group. |
| ![Group members](img/pes6/group-two-members.jpg) | The group with an invited second member, 2/16. |
| ![Group withdrawal](img/pes6/group-withdrawn.jpg) | Group > Withdrawal by a member: "Withdrawn." |
| ![Group kick](img/pes6/group-kick-panel.jpg) | A member kicked from the web panel: the other member's list drops to 2/16 and the kicked client's Group menu offers Create. |
| ![Group handover](img/pes6/group-handover-panel.jpg) | Handover from the panel: the new leader is listed first, the old leader is a recruiter. |
| ![Room of four](img/pes6/room-four.jpg) | Four clients in one PES6 room, all four participating. |
| ![2 vs 2 kick-off](img/pes6/four-distinct-addresses-kickoff.jpg) | The 2 vs 2 at kick-off on four clients, each with its own source address. |
| ![2 vs 2 result](img/pes6/four-changed-sides-result.jpg) | Full time of a 2 vs 2 with changed sides: all four on the result screen. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2008</b></summary>

![Two PES 2008 clients in the same online match](img/pes2008.jpg)

<blockquote>

<details>
<summary>PES 2008: login, room search and join, a room match peer to peer, results and rankings</summary>

| | |
|-|-|
| ![Online menu](img/pes2008/online-menu.jpg) | The online menu after the login and the player file. |
| ![Registered mode refusal](img/pes2008/registered-refused.jpg) | Registered mode: a CD key no panel account linked is refused at login. |
| ![Room created](img/pes2008/room-created.jpg) | A Friendly Match room, created. |
| ![Room search](img/pes2008/room-search.jpg) | The other player's room search finds it. |
| ![Room details](img/pes2008/room-enter.jpg) | The room's details before entering. |
| ![Room joined](img/pes2008/room-joined.jpg) | Both players in the room, home and away. |
| ![Team select](img/pes2008/team-select.jpg) | Team selection: Ireland against Poland. |
| ![Line-ups](img/pes2008/lineup.jpg) | The line-ups before kickoff. |
| ![Kickoff](img/pes2008/kickoff.jpg) | Kickoff, peer to peer. |
| ![Half time](img/pes2008/half-time.jpg) | Half time. |
| ![Full time](img/pes2008/full-time.jpg) | The result after extra time, 0-0. |
| ![Back in the room](img/pes2008/back-in-room.jpg) | Both players back in the room. |
| ![Room chat](img/pes2008/room-chat.jpg) | Room chat, as the other player sees it. |
| ![Results](img/pes2008/results.jpg) | Results of the last 20 matches, from the stored history. |
| ![Player profile](img/pes2008/player-profile.jpg) | The player profile from the stored record. |
| ![Ranking](img/pes2008/ranking.jpg) | The overall ranking board, from this server's web service. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2009</b></summary>

![Two PES 2009 clients in the same online match](img/pes2009.jpg)

<blockquote>

<details>
<summary>PES 2009: login, lobby, chat, friends, mail, invitations, room and quick matches to stored results, division rankings (the ranking-match page and the message poll are built from the client's reader, not yet seen on a screen)</summary>

| | |
|-|-|
| ![Lobby list](img/pes2009/lobby-list.jpg) | The server's lobbies, after the Konami ID login and the player file. |
| ![Lobby](img/pes2009/lobby.jpg) | The first player alone in Lobby 1. |
| ![Profile](img/pes2009/profile-card.jpg) | A player's own profile card: favourite team, player, location and comment as set on `0x4120`, kept across a server restart. |
| ![Lobby chat](img/pes2009/lobby-chat.jpg) | Lobby chat between the two players. |
| ![Room created](img/pes2009/room-created.jpg) | A match room, created. |
| ![Lobby, two players](img/pes2009/lobby-two.jpg) | The second player sees the first in his Match Room. |
| ![Room search](img/pes2009/room-search.jpg) | The room search finds it. |
| ![Room joined](img/pes2009/room-joined.jpg) | Both players in the room. |
| ![Password refused](img/pes2009/password-refused.jpg) | A password room refuses a wrong password; the right one then joins. |
| ![Room chat](img/pes2009/room-chat.jpg) | Room chat. |
| ![Friend list](img/pes2009/friend-list.jpg) | A friend request accepted: the friend, his lobby and his room. |
| ![Mail](img/pes2009/mail.jpg) | A mail from the other player, read in the Inbox. |
| ![Invitation](img/pes2009/invitation.jpg) | An invitation sent by name (`0x4c20`), in the invitee's list. |
| ![Invitation accepted](img/pes2009/invitation-joined.jpg) | The invitation accepted: the invitee seated in the inviter's room. |
| ![Player settings](img/pes2009/player-settings.jpg) | Start Match: player settings. |
| ![Kickoff](img/pes2009/kickoff.jpg) | Kickoff, peer to peer. |
| ![Full time](img/pes2009/full-time.jpg) | Full time after extra time, 0-0. |
| ![Scorers](img/pes2009/scorers.jpg) | A 1-0, Austria against Bulgaria, with its goal; both teams and the goal are stored. |
| ![Ratings](img/pes2009/ratings-after.jpg) | The ratings after a 1-0, from the server's records. |
| ![Quick match](img/pes2009/quick-match.jpg) | Quick Match: paired and kicked off. |
| ![Rating](img/pes2009/rating.jpg) | The Quick Match's points table: 516 to 531 and 484 to 469. |
| ![Records](img/pes2009/records.jpg) | The stored draw in the other player's Records. |
| ![Ranking](img/pes2009/ranking.jpg) | Overall Rankings: rating, division and W/D/L from the server's records. |
| ![Division](img/pes2009/division-3b.jpg) | Division 3B Rankings after a Quick Match draw: the player, rating and W/D/L, and the player's own rank. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2010</b></summary>

![Two PES 2010 clients in the same online match](img/pes2010.jpg)

<blockquote>

<details>
<summary>PES 2010: GAME ID login, lobby, a room, quick match (1 vs 1 and 2 vs 2), a match played to its stored result</summary>

| | |
|-|-|
| ![Online menu](img/pes2010/online-menu.jpg) | The online menu, after the GAME ID login and the player file. |
| ![Lobby](img/pes2010/lobby.jpg) | Both players in Lobby 1. |
| ![User list](img/pes2010/user-list.jpg) | The lobby's user list, both players with rating and division. |
| ![Room list](img/pes2010/room-list.jpg) | The Match Room List shows the room the other player created. |
| ![Room](img/pes2010/room.jpg) | Both players in the room, HOME and AWAY. |
| ![Match setup](img/pes2010/match-setup.jpg) | Start Match: the match setup screen, KICK-OFF. |
| ![Kickoff](img/pes2010/kickoff.jpg) | Kickoff, peer to peer. |
| ![Result](img/pes2010/result.jpg) | The result after penalties, 0-0 (3-1), stored by the server. |
| ![Back in the lobby](img/pes2010/back-in-lobby.jpg) | Both players back in Lobby 1 after the match. |
| ![Quick match found](img/pes2010/quick-match-found.jpg) | Quick Match, 1 vs 1 Ranking Match: the opponent is found. |
| ![Quick match rating](img/pes2010/quick-match-rating.jpg) | The rating table after the match. |
| ![Quick match result](img/pes2010/quick-match-result.jpg) | The result menu: Match Details, Add friend and the way back to Quick Match. |
| ![2 vs 2 setup](img/pes2010/two-vs-two-room.jpg) | 2 VS. 2 (Ranking Match): four users, a guest on each console, before kick-off. |
| ![2 vs 2 kick-off](img/pes2010/two-vs-two-kickoff.jpg) | The 2 vs 2 match at kick-off. |
| ![2 vs 2 full time](img/pes2010/two-vs-two-full-time.jpg) | Full time: the rating table. |
| ![2 vs 2 result](img/pes2010/two-vs-two-result.jpg) | The result menu lists all four users. |
| ![Quick Match data](img/pes2010/quick-match-numbers.jpg) | Quick Match data: another client is searching a Ranking 2 vs 2 with a guest, so the 2 VS. 2 (Ranking Match) row shows 2. |
| ![Room chat](img/pes2010/room-chat.jpg) | Room chat, as the other player sees it (lobby chat works the same). |
| ![Friend request](img/pes2010/friend-request-sent.jpg) | Add friend from the result menu: "Friend Request sent." |
| ![Friend requests](img/pes2010/friend-requests.jpg) | The receiving player's Friends List Manager shows the request. |
| ![Friend accepted](img/pes2010/friend-accepted.jpg) | Accepting the request. |
| ![Black list](img/pes2010/black-list.jpg) | The Black List Manager with the blocked player. |
| ![Profile](img/pes2010/profile.jpg) | The other player's profile card. |
| ![User search](img/pes2010/user-search.jpg) | User Search: players whose name contains the text. |
| ![Mail sent](img/pes2010/mail-sent.jpg) | Messages: the sent message in the Outbox. |
| ![Mail read](img/pes2010/mail-read.jpg) | The receiving player reads it, with Reply and Delete. |
| ![Weekly periods](img/pes2010/weekly-periods.jpg) | Weekly Rankings: this week and the four before it. |
| ![Overall rankings](img/pes2010/overall-rankings.jpg) | Overall Rankings: both players, by rating. |
| ![Weekly ranking](img/pes2010/weekly-last-week.jpg) | Weekly Rankings: last week's players. |
| ![Division 3B](img/pes2010/division-3b-rankings.jpg) | Division Rankings: Division 3B lists only its own player. |
| ![Room kick](img/pes2010/room-kick-removed.jpg) | The owner removes a member from the room; the removed client is told. |
| ![Match history](img/pes2010/match-history.jpg) | Ranking Match History: the last matches with their scores. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2011</b></summary>

![Two PES 2011 clients in the same online match](img/pes2011.jpg)

<blockquote>

<details>
<summary>PES 2011: lobby, rooms, Quick Match, rankings, communities, a cup, Master League Online, friends and mail</summary>

| | |
|-|-|
| ![Lobby](img/pes2011/lobby.jpg) | Both players in Lobby 1. |
| ![Room list](img/pes2011/room-list.jpg) | The Match Room List shows the room the other player created. |
| ![Room](img/pes2011/room.jpg) | Both players in the room. |
| ![In play](img/pes2011/in-play.jpg) | A room match in play after Start Match, the data sync passed. |
| ![Quick match setup](img/pes2011/quick-match-setup.jpg) | Quick Match: both players paired, match setup before kick-off. |
| ![Quick match result](img/pes2011/quick-match-result.jpg) | Team Results after a Quick Match. |
| ![Overall rankings](img/pes2011/overall-rankings.jpg) | Online Ranking: Overall Rankings from the server's records. |
| ![Last week](img/pes2011/last-week-rankings.jpg) | Last Week's Rankings, from that week's matches. |
| ![This week](img/pes2011/this-week-rankings.jpg) | This Week's Rankings after a match played that day. |
| ![Sort](img/pes2011/rankings-sort-menu.jpg) | Overall Rankings: the Sort menu (Rating, Wins, Draws, Losses, Matches, Consecutive Wins, Win Percentage). |
| ![Results](img/pes2011/ranking-match-results.jpg) | Ranking Match Results: the last 20 matches. |
| ![Division 5](img/pes2011/division-5-rankings.png) | Division Rankings: each division lists only its own players. |
| ![Community list](img/pes2011/community-list.jpg) | Online > Community lists the player's community. |
| ![Community search](img/pes2011/community-search.jpg) | A second player finds the community by name. |
| ![Community joined](img/pes2011/community-joined.jpg) | Joined: the community has two members. |
| ![Community room list](img/pes2011/community-room-list.jpg) | Another member sees the room in the community's list. |
| ![Community match](img/pes2011/community-match.jpg) | A Community Match in play. |
| ![Community match results](img/pes2011/community-match-results.jpg) | Results after the Community Match. |
| ![Competition list](img/pes2011/competition-list.jpg) | Online > Competition lists the server's four cups. |
| ![Competition team](img/pes2011/competition-team.jpg) | Choosing the team to enter with. |
| ![Qualifier paired](img/pes2011/competition-qualifier-paired.jpg) | To Next Match pairs the two entrants. |
| ![Standings](img/pes2011/competition-standings.jpg) | Qualifying Round Standings after the match. |
| ![MLO welcome](img/pes2011/mlo-welcome.jpg) | Master League Online, first entry. |
| ![MLO home](img/pes2011/mlo-home.jpg) | Master League Online home with the new club. |
| ![MLO pre-match](img/pes2011/mlo-prematch.jpg) | A Master League Online match: two clubs paired. |
| ![MLO income](img/pes2011/mlo-income.jpg) | After the match: the club's income and funds. |
| ![MLO division](img/pes2011/mlo-division.jpg) | Division Data: the club's points and the next division's floor. |
| ![Sign player](img/pes2011/mlo-sign-player.jpg) | Master League Online: the transfer market search lists the game's players. |
| ![Signed](img/pes2011/mlo-signed.jpg) | A player signed for the club. |
| ![Personal Data Manager](img/pes2011/friends-personal-data-manager.jpg) | Quick Match Menu > Options > Personal Data Manager: the social screens. |
| ![User search](img/pes2011/friends-user-search.jpg) | User Search finds the other player by name. |
| ![Add friend](img/pes2011/friends-add-friend-popup.jpg) | A search result's pop-up offers Add friend. |
| ![Request sent](img/pes2011/friends-request-sent.jpg) | The friend request is sent. |
| ![Friend requests](img/pes2011/friends-request-list.jpg) | The other player sees the request, logged in. |
| ![Accepted](img/pes2011/friends-accepted.jpg) | The request accepted. |
| ![Friends list](img/pes2011/friends-list.jpg) | The friends list, with online status. |
| ![Compose](img/pes2011/mail-compose.jpg) | A message to the friend. |
| ![Outbox](img/pes2011/mail-outbox.jpg) | The sender's Outbox. |
| ![Inbox](img/pes2011/mail-inbox.jpg) | The friend's Inbox. |
| ![Message](img/pes2011/mail-inbox-detail.jpg) | The message opened, Reply enabled. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2012</b></summary>

![Two PES 2012 clients in the same online match](img/pes2012.jpg)

<blockquote>

<details>
<summary>PES 2012: Quick Match (1 vs 1 and 2 vs 2), rankings, communities and leagues, a cup, Master League Online, friends and mail</summary>

| | |
|-|-|
| ![Terms of Use](img/pes2012/terms.jpg) | Terms of Use, served by this server. |
| ![Online top menu](img/pes2012/online-menu.jpg) | The online top menu. |
| ![Select Team](img/pes2012/select-team.jpg) | Select Team: North London. |
| ![2 vs 2 room](img/pes2012/two-vs-two-room.jpg) | Ranking Match (2 VS. 2): four users, a guest on each console. |
| ![2 vs 2 kick-off](img/pes2012/two-vs-two-kickoff.jpg) | The 2 vs 2 match at kick-off. |
| ![2 vs 2 full time](img/pes2012/two-vs-two-full-time.jpg) | Full time. |
| ![2 vs 2 result](img/pes2012/two-vs-two-results.jpg) | Ranking Match Results lists the 2 vs 2. |
| ![Ranking Match Results](img/pes2012/match-results.jpg) | Ranking Match Results: the Quick Match is listed after full time. |
| ![Overall Rankings](img/pes2012/overall-rankings.jpg) | Overall Rankings on the online menu, filled from the server's records. |
| ![Latest Competition Results](img/pes2012/latest-competition-after-restart.jpg) | Latest Competition Results after a server restart: the stored cup, its winner and its original date. |
| ![This week](img/pes2012/this-week-rankings.jpg) | This Week's Rankings, PES 2012's own players by this week's matches. |
| ![Last week](img/pes2012/last-week-rankings.jpg) | Last Week's Rankings with that week's dates. |
| ![Division 5](img/pes2012/division-5-rankings.png) | Division Rankings: each division lists only its own players. |
| ![Lobby room list](img/pes2012/lobby-room-list.jpg) | Match Lobby: a second player sees the room and its owner. |
| ![Room settings](img/pes2012/lobby-room-settings.jpg) | The room's details on the joiner: the owner's match settings (5 minutes, Random, Short). |
| ![Room after the match](img/pes2012/lobby-room-after-match.jpg) | A lobby room after its match played to full time: both players back in the room. |
| ![Community list](img/pes2012/community-list.jpg) | Online > Community lists the player's community. |
| ![New topic](img/pes2012/community-new-topic.jpg) | Community Board > Create New Topic > Next opens the new topic. |
| ![Community search](img/pes2012/community-search.jpg) | A second player finds the community. |
| ![Community joined](img/pes2012/community-joined.jpg) | Joined and inside the community. |
| ![Community room list](img/pes2012/community-room-list.jpg) | Community Match: the room another member created. |
| ![Community match](img/pes2012/community-match.jpg) | A Community Match in play. |
| ![League list](img/pes2012/community-league-list.jpg) | A community league created and listed. |
| ![League home](img/pes2012/community-league-home.jpg) | Inside the league after taking a cell. |
| ![League pre-match](img/pes2012/community-league-match-prematch.png) | A league fixture requested and accepted: both clients on the pre-match screen. |
| ![League kick-off](img/pes2012/community-league-match-kickoff.png) | The league match in play. |
| ![League standings](img/pes2012/community-league-standings.png) | After full time: the draw in the league standings. |
| ![Competition list](img/pes2012/competition-list.jpg) | Online > Competition lists the server's four cups. |
| ![Competition qualifying](img/pes2012/competition-qualifying.jpg) | Entered with a team: the Qualifying Round. |
| ![Champion](img/pes2012/competition-champion.png) | Two-Player Cup: the champion celebrates after the final. |
| ![Latest Competition Results](img/pes2012/top-menu-latest-competition.png) | Top menu: Latest Competition Results shows the winner. |
| ![MLO welcome](img/pes2012/mlo-welcome.jpg) | Master League Online, first entry. |
| ![MLO home](img/pes2012/mlo-home.jpg) | Master League Online home with the new club. |
| ![MLO pre-match](img/pes2012/mlo-prematch.jpg) | A Master League Online match: two clubs paired. |
| ![MLO income](img/pes2012/mlo-income.jpg) | After the match: the club's income and funds. |
| ![Sign player](img/pes2012/mlo-sign-player.jpg) | Master League Online: the transfer market lists the game's players. |
| ![Signed](img/pes2012/mlo-signed-rated.png) | A player signed: transfer and contract fee charged. |
| ![Options](img/pes2012/friends-options-menu.jpg) | Online > Options: Online Settings and Personal Data Manager. |
| ![Personal Data Manager](img/pes2012/friends-personal-data-manager.jpg) | Personal Data Manager: the social screens. |
| ![User search](img/pes2012/friends-user-search.jpg) | User Search finds the other player. |
| ![Add friend](img/pes2012/friends-add-friend-popup.jpg) | A search result's pop-up offers Add friend. |
| ![Confirm request](img/pes2012/friends-send-request.jpg) | Send a Friend Request to Yara. |
| ![Request sent](img/pes2012/friends-request-sent.jpg) | The friend request is sent. |
| ![Friend requests](img/pes2012/friends-request-list.jpg) | The other player sees the request, logged in. |
| ![Accepted](img/pes2012/friends-accepted.jpg) | The request accepted. |
| ![Friends list](img/pes2012/friends-list.jpg) | The friends list, with online status. |
| ![Compose](img/pes2012/mail-compose.jpg) | A message to the friend. |
| ![Outbox](img/pes2012/mail-outbox.jpg) | The sender's Outbox. |
| ![Inbox](img/pes2012/mail-inbox.jpg) | The friend's Inbox. |
| ![Message](img/pes2012/mail-inbox-detail.jpg) | The message opened, Reply and Delete. |
| ![Black list](img/pes2012/friends-black-list.jpg) | The Black List Manager after blocking a player. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2013</b></summary>

![Two PES 2013 clients in the same online match](img/pes2013.jpg)

<blockquote>

<details>
<summary>PES 2013: lobby, rooms, friends, communities and rankings</summary>

| | |
|-|-|
| ![Top menu](img/pes2013/top-menu.jpg) | The top menu on both clients, logged in. |
| ![Match menu](img/pes2013/match-menu.jpg) | Match: Exhibition, Ranking Match, Online Lobby. |
| ![Lobby list](img/pes2013/lobby-list.jpg) | The server's lobbies. |
| ![Lobby](img/pes2013/lobby.jpg) | Both players in Lobby 1. |
| ![Room settings](img/pes2013/room-settings.jpg) | A match room's settings. |
| ![Room list](img/pes2013/room-list.jpg) | The room in the other player's list. |
| ![Room](img/pes2013/room.jpg) | Both players in the room. |
| ![Team select](img/pes2013/team-select.jpg) | Team select on both. |
| ![Online Ranking](img/pes2013/online-ranking.jpg) | Overall Ranking Match Rankings, by rating, with its user count. |
| ![Skill level](img/pes2013/ranking-user-skill-level.jpg) | A player's Ranking Match page: the skill level (Amateur at rating 518) follows the rating. |
| ![Online Record](img/pes2013/online-record.jpg) | Online Record, Ranking Match page. |
| ![Room user list](img/pes2013/friends-add-friend-popup.jpg) | Room > User List: another user's pop-up offers Add friend. |
| ![Request sent](img/pes2013/friends-request-sent.jpg) | The friend request is sent. |
| ![Already sent](img/pes2013/friends-already-sent.jpg) | A repeat request: the client's own refusal text. |
| ![New request](img/pes2013/mail-new-indicator.jpg) | The other client's top bar shows the envelope. |
| ![Online Settings](img/pes2013/friends-online-settings.jpg) | Options > Online Settings: Friends List Manager and Match Block List. |
| ![Requests](img/pes2013/friends-request-list.jpg) | Request Friend Add lists the asker. |
| ![Accept](img/pes2013/friends-accept-popup.jpg) | The asker's pop-up: User Details, Accept, Decline. |
| ![Accepted](img/pes2013/friends-accepted.jpg) | Accepted Friend Request. |
| ![Friends list](img/pes2013/friends-list.jpg) | The friends list. |
| ![User details](img/pes2013/friends-user-details.jpg) | A friend's User Details. |
| ![Remove friend](img/pes2013/friends-remove-confirm.jpg) | Remove Friend removes both players from each other's list. |
| ![Declined](img/pes2013/friends-declined.jpg) | Decline Friend Request. |
| ![Online Record, Master League](img/pes2013/online-record-ml.jpg) | Online Record, the Master League page from the stored club. |
| ![Master League Sign Player](img/pes2013/ml-sign-player-list.jpg) | Master League Online > Sign Player > Show All Players: the install's 7,939 players with the client's own names and ratings. |
| ![Master League Sign Player cost](img/pes2013/ml-sign-player-price.jpg) | The Sign dialog of an 87-rated player: a transfer fee of 209,000 and a contract fee of 5,000, priced by that rating. |
| ![Community overlay](img/pes2013/community-overlay.jpg) | The community overlay: members and the session buttons. |
| ![Community home](img/pes2013/community-home.jpg) | A community's home: season, standing, contributors. |
| ![Season rankings](img/pes2013/season-rankings.jpg) | The community league's season table. |
| ![Life-time points](img/pes2013/lifetime-points.jpg) | Top 100 Life-time Points after a restart, a community whose member has not logged in since included. |
| ![Group Completion](img/pes2013/group-completion.jpg) | Group Completion, the leagues read from the install. |
| ![Group Completion member](img/pes2013/group-completion-member.jpg) | A team unlocked by a member's Ranking Match win, under the member's name. |
| ![Community recommendation](img/pes2013/community-recommendation.jpg) | After a match, the opponent's community recommended by name. |
| ![Cup final](img/pes2013/cup-final.jpg) | A Two-Player Cup final on both clients, after the qualifying round. |
| ![Cup commendation](img/pes2013/cup-commendation.jpg) | The champion's commendation. |
| ![Cup winner](img/pes2013/cup-winner.jpg) | The cup home after the final: Winner. |
| ![Final closing screens](img/pes2013/cup-final-both-screens.jpg) | After a final decided on penalties: the winner's nickname and rating, the runner-up's commendation. |
| ![Final results](img/pes2013/cup-results-winner-runnerup.jpg) | Cup home after the final: Winner (rank 1) and Runner-up (rank 2). |
| ![Inter Community Match sessions](img/pes2013/icm-sessions.jpg) | Inter Community Match sessions of two communities, one console and a test-only phantom member each. |
| ![Inter Community Match kick-off](img/pes2013/icm-prematch.jpg) | The two sessions paired across communities, before kick-off. |
| ![Inter Community Match records](img/pes2013/icm-season-row.jpg) | Each community's Inter Community Matches on its session screen. |
| ![Inter Community Match win rate](img/pes2013/icm-win-rate.jpg) | Top 100 IC Match Stats: each community's win rate. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2014</b></summary>

![Two PES 2014 clients in the same online match](img/pes2014.jpg)

<blockquote>

<details>
<summary>PES 2014: lobby, room, a played match, Quick Match, Master League Online and rankings</summary>

| | |
|-|-|
| ![Match menu](img/pes2014/match-menu-online-items.jpg) | Match: Ranking Match, Friendly Match Lobby and Team Play Lobby (the online entries appear once the client's menu flags are set). |
| ![Cup menu](img/pes2014/competition-cup-menu.jpg) | Competition > Online Competition: the cup menu on both clients after entry (2/2 users). |
| ![Cup result](img/pes2014/competition-my-results.jpg) | The same cup after a qualifying match: the match is credited, Win on one client and Loss on the other. |
| ![Lobby list](img/pes2014/lobby-list.jpg) | Select server: Lobby 1 to 4. |
| ![Room list](img/pes2014/room-list.jpg) | Match Room List. |
| ![Room](img/pes2014/friendly-room.jpg) | The room owner waiting for a second player. |
| ![Team Play room](img/pes2014/team-play-room.jpg) | Team Play Lobby: both players in one room (2/22), before Start Match. |
| ![Team Play, three clients](img/pes2014/team-play-three-clients-select-position.jpg) | Team Play Lobby with three clients, two on one side: Select Position on all three. |
| ![Team Play full time](img/pes2014/team-play-full-time.jpg) | The Team Play match at full time on both clients through the game relay: the same stats. |
| ![Team stats](img/pes2014/team-stats-both-clients.jpg) | Full time on both clients: the same Team Stats. |
| ![After the match](img/pes2014/friendly-room-after-match.jpg) | The room after the match: 1 match, 0 wins and 1 win. |
| ![Quick Match](img/pes2014/quick-match-settings.jpg) | Quick Match Settings. |
| ![Add guest](img/pes2014/guest-added.jpg) | Quick Match Settings > Add Guest User: START on a second controller closes the dialog and adds the guest. |
| ![Guest match](img/pes2014/guest-ranking-in-match.jpg) | A Ranking Match with a guest on each client, both in play. |
| ![Ranking Match](img/pes2014/ranking-full-time-stats.jpg) | A Ranking Match at full time on both clients. |
| ![Ranking result](img/pes2014/ranking-result-both-clients.jpg) | A Ranking Match at full time with its result sent to both clients. |
| ![Rankings](img/pes2014/ranking-board.jpg) | Statistics > Overall Ranking Match Rankings: every rated PES 2014 player. |
| ![Master League Online](img/pes2014/master-league-home.jpg) | Master League Online: each client's new club on its home screen. |
| ![Master League squad limit](img/pes2014/master-league-squad-limit.jpg) | My Team > Sign Player on a full team: the client's own refusal, the most a team may hold is 23. |
| ![Master League change league](img/pes2014/master-league-change-league.jpg) | Change League back to a league already played in: the team of each league is kept on the server and loaded again. |
| ![Master League Sign Player](img/pes2014/master-league-sign-player.jpg) | My Team > Sign Player > Advanced Search: the market's 9,905 players by the client's own names and ratings. |
| ![Master League Recommended Player Search](img/pes2014/master-league-recommended.jpg) | My Team > Sign Player > Recommended Player Search: players rated 80 to 82, whose costs fall in the band the client keeps (a twentieth to a sixteenth of the total assets), three per position. |
| ![Master League records](img/pes2014/master-league-records.jpg) | After a Master League Quick Match: Matches 1, 0 wins, 1 draw, 0 losses on both. |
| ![Master League ranking](img/pes2014/master-league-ranking.jpg) | Ranking > Match: both clubs listed with their rating. |
| ![User details](img/pes2014/user-profile.jpg) | Pre-match User List > User Details: the opponent's profile. |
| ![Room profile](img/pes2014/room-user-profile.jpg) | A Friendly Match Lobby room after its match: the User List opens the Profile. No screen offers Add Friend. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2015</b></summary>

![Two PES 2015 clients in the same Quick Match](img/pes2015.jpg)

<blockquote>

<details>
<summary>PES 2015: online menu, lobby, room, Team Play, divisions and a paired Quick Match</summary>

| | |
|-|-|
| ![myClub squad](img/pes2015/myclub-squad-list.jpg) | myClub > Squad List: the starter squad read from the install. |
| ![myClub manager hired](img/pes2015/myclub-manager-hired.jpg) | myClub > Contract > Hire Manager: a manager hired for 5,000 GP. |
| ![myClub agent](img/pes2015/myclub-agent-signed.jpg) | myClub > Contract > Sign Player: Top Agent, bought for 5,000 GP and used. |
| ![myClub vs COM](img/pes2015/myclub-vs-com-full-time.jpg) | myClub vs COM at full time. |
| ![Competition list](img/pes2015/competition-list.jpg) | Match > Online Competition lists the operator's cup. |
| ![Competition result](img/pes2015/competition-result.jpg) | Qualifying Round Data: the cup match after "To Next Match" paired both clients. |
| ![Competition rankings](img/pes2015/competition-ranking.jpg) | Overall Rankings of the cup with both players. |
| ![Online menu](img/pes2015/online-menu.jpg) | Logged in: the online main menu with the player's GP and level. |
| ![Lobby list](img/pes2015/lobby-list.jpg) | Friendly Match Lobby: Lobby 1 to 4. |
| ![Room list](img/pes2015/room-list.jpg) | Match Room List. |
| ![Room](img/pes2015/room-owner.jpg) | The room owner waiting for an opponent. |
| ![Team Play room](img/pes2015/team-play-room.jpg) | Team Play Lobby: both players in one room (2/22), each waiting to start. |
| ![Team Play match](img/pes2015/team-play-match.jpg) | Team Play Lobby: the match in play on both clients through the game relay. |
| ![Team Play full time](img/pes2015/team-play-full-time.jpg) | The same match at "Time Up": the same stats on both. |
| ![Three clients in a match](img/pes2015/team-play-three-match.jpg) | Team Play Lobby: three clients in the same match, two on one side. |
| ![Three clients](img/pes2015/team-play-three-players.jpg) | The same three back in one room (3/22) after full time. |
| ![Divisions](img/pes2015/divisions.jpg) | Online Divisions: the Division 12 season table. |
| ![Searching](img/pes2015/searching.jpg) | Searching for an Opponent. |
| ![Match menu](img/pes2015/match-menu-both-clients.jpg) | Quick Match: both clients paired on the Match Menu. |
| ![Room after the match](img/pes2015/room-after-match.jpg) | A room match's two players back in their room after the result. |
| ![Guest match](img/pes2015/guest-in-match.jpg) | Quick Match with a guest on each client: both in the same match, 0-0 late in the first half. |
| ![Quick Match results](img/pes2015/quick-match-results.jpg) | Quick Match: both clients on the Results menu after the result. |
| ![Changes in rating](img/pes2015/changes-in-rating.jpg) | Online Divisions: the rating change on both clients. |
| ![Rankings](img/pes2015/rankings.jpg) | Online Divisions > Ranking: both players on the board. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2016</b></summary>

![Two PES 2016 clients in the same room match](img/pes2016.jpg)

<blockquote>

<details>
<summary>PES 2016: online menu, lobby, room matches, Team Play, Quick Match, divisions and rankings</summary>

| | |
|-|-|
| ![myClub Top Agent](img/pes2016/myclub-top-agent.jpg) | myClub > Contract > Sign Player: Top Agent lists the Standard Agent. |
| ![myClub signing](img/pes2016/myclub-agent-signed.jpg) | The agent used: New Signing Announced. |
| ![myClub manager](img/pes2016/myclub-manager-hired.jpg) | A manager hired for GP. |
| ![myClub vs COM](img/pes2016/myclub-vs-com-result.jpg) | myClub vs COM at full time, the result sent. |
| ![Competition list](img/pes2016/competition-list.jpg) | Match > Online Competition lists the operator's cup. |
| ![Competition menu](img/pes2016/competition-menu.jpg) | After the team is set: the cup menu with the qualifying round, 2/2 users. |
| ![Competition result](img/pes2016/competition-result.jpg) | Qualifying Round Data: the cup match after "To Next Match" paired both clients. |
| ![Competition rankings](img/pes2016/competition-ranking.jpg) | Overall Rankings of the cup with both players. |
| ![Online menu](img/pes2016/online-menu.jpg) | Logged in: the online main menu with GP and coins. |
| ![Lobby list](img/pes2016/lobby-list.jpg) | Friendly Match Lobby: Lobby 1 to 4. |
| ![Room owner](img/pes2016/room-owner.jpg) | The room owner waiting for an opponent. |
| ![Room list](img/pes2016/room-list-with-room.jpg) | The second player's room list with the room. |
| ![Room](img/pes2016/room-both.jpg) | Both players in the room, ready to start. |
| ![Full time](img/pes2016/full-time-both-clients.jpg) | Full time on both clients: the same Player Rankings. |
| ![Second match](img/pes2016/second-match-team-select.jpg) | The next match from the same room: team selection on both. |
| ![Team Play room](img/pes2016/team-play-room.jpg) | Team Play Lobby: both players in one room (2/22), each waiting to start. |
| ![Team Play match](img/pes2016/team-play-match.jpg) | Team Play Lobby: the match in play on both clients through the game relay. |
| ![Team Play full time](img/pes2016/team-play-full-time.jpg) | The same match at "Time Up": the same stats on both. |
| ![Three clients](img/pes2016/team-play-three-players.jpg) | Team Play Lobby: three clients back in one room (3/22) after a match played to full time, two on one side. |
| ![Quick Match](img/pes2016/quick-match-menu.jpg) | Quick Match: both clients paired on the Online Match menu. |
| ![Quick Match full time](img/pes2016/quick-match-full-time.jpg) | Quick Match at full time on both clients. |
| ![Changes in rating](img/pes2016/changes-in-rating.jpg) | Online Divisions: the rating change on both clients after the match. |
| ![Rankings](img/pes2016/rankings.jpg) | Online Divisions > Ranking: both players on the board. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2017</b></summary>

![Two PES 2017 clients in the same online match](img/pes2017.jpg)

<blockquote>

<details>
<summary>PES 2017: the Friendly Match Lobby, Team Play and myClub</summary>

| | |
|-|-|
| ![Home](img/pes2017/main-menu.jpg) | Home, online, with the server's wallet. |
| ![Match tab](img/pes2017/match-tab.jpg) | Match: Quick Match, Online Divisions, the lobbies. |
| ![Lobby list](img/pes2017/lobby-list.jpg) | The server's lobbies. |
| ![Competition list](img/pes2017/competition-list.jpg) | Competition > Online lists the operator's cup. |
| ![Competition details](img/pes2017/competition-details.jpg) | The cup's details before Enter. |
| ![Competition menu](img/pes2017/competition-menu.jpg) | After the team is set: the cup menu with the qualifying round. |
| ![Competition result](img/pes2017/competition-result.jpg) | Qualifying Round Data: the match result after "To Next Match" paired both clients. |
| ![Competition rankings](img/pes2017/competition-ranking.jpg) | Overall Rankings of the cup with both players. |
| ![Room list](img/pes2017/room-list.jpg) | A lobby's match room list. |
| ![Create room](img/pes2017/create-room.jpg) | Match room settings. |
| ![Room](img/pes2017/room.jpg) | A match room, waiting for an opponent. |
| ![Team Play match](img/pes2017/team-play-match.jpg) | Team Play Lobby: two clients in one match through the game relay. |
| ![Team Play full time](img/pes2017/team-play-full-time.jpg) | The same match at "Time Up", the same stats on both. |
| ![Team Play rematch](img/pes2017/team-play-rematch.jpg) | After a full match both players are back in the room and start the next one: team select on both. |
| ![myClub squad](img/pes2017/myclub-squad.jpg) | myClub: a starter squad of PES 2017 cards, from the operator's install. |
| ![vs COM](img/pes2017/myclub-vs-com.jpg) | myClub vs COM: both squads before kickoff. |
| ![Last 20 Results](img/pes2017/myclub-last20.jpg) | The vs COM result on the Last 20 Results strip. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2018</b></summary>

![Two PES 2018 clients in the same online match](img/pes2018.jpg)

<blockquote>

<details>
<summary>PES 2018: login, Quick Match, a two-client room match and myClub</summary>

| | |
|-|-|
| ![Terms](img/pes2018/terms.jpg) | Terms of Use, served by this server. |
| ![Home](img/pes2018/main-menu.jpg) | Home with the online tiles after the Steam login. |
| ![Quick Match](img/pes2018/quick-match-menu.jpg) | Matchmaking Settings. |
| ![Searching](img/pes2018/quick-match-searching.jpg) | Searching for an Opponent. |
| ![Cancel](img/pes2018/quick-match-cancel.jpg) | Cancel? during the search; Yes sends the cancel and returns to Matchmaking Settings. |
| ![Lobbies](img/pes2018/friendly-lobby-list.jpg) | Friendly Match Lobby, Select server. |
| ![Room](img/pes2018/friendly-lobby-room.jpg) | A Match Room set up and open. |
| ![Team select](img/pes2018/room-match-team-select.jpg) | The second player has joined; team select. |
| ![Half time](img/pes2018/room-match-half-time.jpg) | Half time of the room match (5 minutes). |
| ![Full time](img/pes2018/room-match-full-time.jpg) | Full time, 0-0. |
| ![Back in the room](img/pes2018/room-match-after.jpg) | Both players back in the room, 1 match counted. |
| ![Matchmaking](img/pes2018/quick-match-paired.jpg) | Quick Match: both players paired. |
| ![In play](img/pes2018/quick-match-in-play.jpg) | Quick Match in play. |
| ![Full time](img/pes2018/quick-match-full-time.jpg) | Quick Match full time and player ratings. |
| ![Divisions](img/pes2018/divisions-start.jpg) | Online Divisions, Division 12. |
| ![Divisions paired](img/pes2018/divisions-matchmaking.jpg) | Online Divisions: paired. |
| ![Divisions result](img/pes2018/divisions-full-time.jpg) | Online Divisions full time. |
| ![Divisions table](img/pes2018/divisions-season-table.jpg) | The season table after the first game. |
| ![Rankings](img/pes2018/rankings-board.jpg) | Extras > Rankings: the Rating board with both players. |
| ![Win-Loss](img/pes2018/rankings-board-3.jpg) | The Win-Loss Records board. |
| ![VS COM](img/pes2018/myclub-vs-com-lineup.jpg) | myClub VS COM: the line-ups. |
| ![VS COM play](img/pes2018/myclub-vs-com-in-play.jpg) | myClub VS COM in play. |
| ![After](img/pes2018/myclub-after-vs-com.jpg) | Squad Management after the match: GP 101,000. |
| ![Competition list](img/pes2018/competition-list.jpg) | Competition > Online Competition lists the operator's cup. |
| ![Competition menu](img/pes2018/competition-menu.jpg) | The cup menu after the team is set: the qualifying round, 2/2 users. |
| ![Competition result](img/pes2018/competition-result.jpg) | Qualifying Round Data: both qualifying matches after "To Next Match" paired the clients. |
| ![Competition rankings](img/pes2018/competition-ranking.jpg) | Overall Rankings of the cup with both players. |
| ![Co-op](img/pes2018/coop-in-play.jpg) | Online Co-op, Casual Match 3 vs COM, through the game relay. |
| ![Co-op full time](img/pes2018/coop-full-time.jpg) | Co-op full time. |
| ![Co-op points](img/pes2018/coop-points.jpg) | CO-OP Points with both players. |
| ![Co-op profile](img/pes2018/coop-profile.jpg) | CO-OP Profile. |
| ![Follow](img/pes2018/follow-setting.jpg) | The Follow screen after the match. |
| ![Clan request](img/pes2018/clan-request.jpg) | Clan Profile of a clan found by search: the request to its owner. |
| ![Clan members](img/pes2018/clan-members.jpg) | Clan Members after the owner accepted: both players, Online CO-OP, last access. |
| ![Clan profile](img/pes2018/clan-profile.jpg) | Clan Profile: owner, recruiting, 2/11 members. |
| ![Clan ranking](img/pes2018/clan-ranking.jpg) | CO-OP Stats > Online CO-OP: Clan Rankings with the clan and its owner. |
| ![Following List](img/pes2018/following-list.jpg) | Following List with the followed player. |
| ![Locked](img/pes2018/following-list-locked.jpg) | The followed player locked. |
| ![Popup](img/pes2018/following-list-popup-locked.jpg) | The popup of a locked row offers Unlock. |
| ![Managers](img/pes2018/myclub-managers.jpg) | myClub: Hire New Managers with Management Skills, Leadership and Adaptability. |
| ![myClub](img/pes2018/myclub-home.jpg) | myClub club home after creating a club. |
| ![Event](img/pes2018/events-list.jpg) | myClub Challenge Cup: the operator's event, listed with its details. |
| ![Event menu](img/pes2018/events-menu.jpg) | The event menu after entry: points and the match day. |
| ![Squad](img/pes2018/myclub-squad.jpg) | Squad Management with 18 cards. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2019</b></summary>

![Two PES 2019 clients in the same online match](img/pes2019.jpg)

<blockquote>

<details>
<summary>PES 2019: login, Quick Match, Online Divisions, a two-client room match, co-op, follows and myClub</summary>

| | |
|-|-|
| ![Home](img/pes2019/main-menu-online.jpg) | Home, online: the CO-OP Room List button and the server's GP and coin balances. |
| ![Agent](img/pes2019/myclub-agent.jpg) | myClub > Contract > Agents > Special Agent: the Standard Agent tile. Using it signs a player. |
| ![Signing conditions](img/pes2019/myclub-agent-signing-conditions.jpg) | The signing conditions: white 100.0%, the one rarity the server's draw gives. |
| ![Manager market](img/pes2019/myclub-manager-market.jpg) | myClub > Contract > Hire Manager: the market's managers with price, Management Skills and Adaptability. Hiring one for GP completes. |
| ![Managers](img/pes2019/myclub-manager-hired.jpg) | myClub Members > Managers List: the hired manager beside the starter. |
| ![Searching](img/pes2019/quick-match-searching.jpg) | Quick Match: Searching for an Opponent. Cancel returns to Matchmaking Settings. |
| ![Online Divisions](img/pes2019/online-divisions.jpg) | Online Divisions: this title's own record, starting at Division 12. |
| ![myClub Club House](img/pes2019/myclub-club-house.jpg) | myClub Club House: the club, its manager and 18 starter cards from the operator's install. |
| ![myClub members](img/pes2019/myclub-members.jpg) | myClub Members List: the starter cards. |
| ![vs COM](img/pes2019/myclub-vs-com.jpg) | myClub vs COM: the opponent and both line-ups. |
| ![vs COM match](img/pes2019/myclub-vs-com-match.jpg) | The vs COM match in play. |
| ![vs COM result](img/pes2019/myclub-after-vscom.jpg) | After the vs COM match: the Club House with the 101,000 GP balance kept. |
| ![Ranked Match](img/pes2019/myclub-ranked-rating.jpg) | myClub Ranked Match between two clients, played to full time: Changes in rating. |
| ![Quick Match pre-match](img/pes2019/quick-match-prematch.jpg) | Quick Match: two clients paired, on the Online Match pre-match screen. |
| ![Quick Match full time](img/pes2019/quick-match-full-time.jpg) | The Quick Match at full time on both. |
| ![Online Divisions match](img/pes2019/online-divisions-prematch.jpg) | Online Divisions: two clients paired in Division 12, on the pre-match screen. |
| ![Season table](img/pes2019/online-divisions-season.jpg) | After the match: the draw on the Division 12 season table. |
| ![Rankings](img/pes2019/ranked-rankings.jpg) | Statistics: both players on the ranked match board. |
| ![Events](img/pes2019/events-menu.jpg) | myClub > What's On > Online Challenge Cup: the event menu after entry. |
| ![Event pre-match](img/pes2019/events-prematch.jpg) | The event match: two clients paired, on the pre-match screen. |
| ![Event awards](img/pes2019/events-awards.jpg) | Awards after the event match played to full time: Competition Cleared. |
| ![Rankings pages](img/pes2019/rankings-total-matches.jpg) | Statistics: the other ranked pages (Total Matches, Win - Loss, Consecutive Wins, Win Rate) show both players too. |
| ![Last 20 matches](img/pes2019/last-20-matches.jpg) | Statistics: results from the last 20 online matches. |
| ![Co-op pre-match](img/pes2019/coop-prematch.jpg) | Online Co-op: two clients grouped through the game relay, on the pre-match screen; the 3 vs COM match was then played to full time on both. |
| ![Follow](img/pes2019/coop-follow-offer.jpg) | After the co-op match: the Follow screen with the other player. |
| ![Locked](img/pes2019/coop-user-locked.jpg) | Following List: Lock answers "User locked." (Unlock also answered). |
| ![Unfollowed](img/pes2019/coop-user-unfollowed.jpg) | Following List: Remove answers "User unfollowed." |
| ![Following List](img/pes2019/coop-following-list.jpg) | Co-op Settings > Following List: the followed player. |
| ![Competition list](img/pes2019/competition-list.jpg) | Online > What's On > Online Competition lists the operator's cup. |
| ![Competition menu](img/pes2019/competition-menu.jpg) | The cup menu on both clients after the team is set: Users/Capacity 2/2. |
| ![Competition pre-match](img/pes2019/competition-prematch.jpg) | "To Next Match" paired the two clients: the Online Match pre-match screen. |
| ![Competition full time](img/pes2019/competition-full-time.jpg) | The qualifying match at full time on both clients. |
| ![Competition results](img/pes2019/competition-results.jpg) | Qualifying Round Data: the match, Win on one client and Loss on the other. |
| ![Competition rankings](img/pes2019/competition-rankings.jpg) | Overall Rankings: both players. |
| ![Room pre-match](img/pes2019/friendly-room-prematch.jpg) | Friendly Match Lobby: two clients in one room, on the pre-match screen. |
| ![Room match](img/pes2019/friendly-room-match.jpg) | The two clients' match in play. |
| ![Full time](img/pes2019/friendly-room-full-time.jpg) | Full time on both. |
| ![After the match](img/pes2019/friendly-room-after-match.jpg) | Both back in the room, one match recorded. |
| ![Friendly lobby room](img/pes2019/friendly-lobby-room.jpg) | Friendly Match Lobby: a 5-minute room waiting for an opponent. |
| ![Online Co-op](img/pes2019/online-coop.jpg) | Online Co-op: Casual Match, Clan Match, stats and settings. |
| ![Clan request](img/pes2019/clan-request.jpg) | Clan Profile of a clan found by Clan Search: the request to its owner. |
| ![Requests Received](img/pes2019/clan-received.jpg) | The owner's Requests Received. |
| ![Clan members](img/pes2019/clan-members.jpg) | Clan Members after the request was accepted. |
| ![Clan records](img/pes2019/clan-records.jpg) | Online CO-OP Records of the clan, summed over its members. |
| ![Clan ranking](img/pes2019/clan-ranking.jpg) | Online CO-OP D1: Clan Rankings with the clan. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2020</b></summary>

![Two PES 2020 clients in the same online match](img/pes2020.jpg)

<blockquote>

<details>
<summary>PES 2020: login, Quick Match, Friendly Match Lobby, divisions, rankings, myClub club creation and a Ranked Match, co-op to full time and follows</summary>

| | |
|-|-|
| ![Signing Conditions](img/pes2020/myclub-agent-signing-conditions.jpg) | myClub > Contract > Agents > Standard Agent > To Profile: the five rates sum to 100%. |
| ![Manager market after a hire](img/pes2020/myclub-manager-market-after-hire.jpg) | Hire Manager after one was hired for GP (95,000 left): the hired manager is gone from the list. |
| ![Top menu](img/pes2020/top-menu.jpg) | The online top menu after login, "No new Live Update available." before it. |
| ![Searching](img/pes2020/quick-match-searching.jpg) | Quick Match: Searching for an opponent. Cancel returns to Matchmaking Settings. |
| ![Quick Match pre-match](img/pes2020/quick-match-prematch.jpg) | Quick Match: two clients paired through the game relay, on the pre-match screen. |
| ![Quick Match full time](img/pes2020/quick-match-full-time.jpg) | The Quick Match at full time on both. |
| ![Friendly room match](img/pes2020/friendly-room-in-match.jpg) | Friendly Match Lobby: a 5-minute room match in play on both clients, carried through the server's TURN relay. |
| ![Season table](img/pes2020/online-divisions-season.jpg) | Online Divisions: the draw on the Division 12 season table. |
| ![Rankings](img/pes2020/ranked-rankings.jpg) | Online Stats: both players on the ranked match board. |
| ![Hire New Managers](img/pes2020/myclub-managers.jpg) | myClub club creation: the managers offered from the operator's install. |
| ![Club House](img/pes2020/myclub-club-house.jpg) | myClub Club House after club creation. |
| ![Co-op match](img/pes2020/coop-match.jpg) | Online Co-op 3 vs COM: two clients on the pitch through the game relay. |
| ![Follow](img/pes2020/follow-setting.jpg) | After the co-op match: the Follow screen with the other player. |
| ![Locked](img/pes2020/follow-locked.jpg) | Following List: Lock answers "User locked." (Unlock and Remove also answered). |
| ![Clan request](img/pes2020/clan-request.jpg) | Clan Profile of a clan found by search: the request to its owner. |
| ![Clan members](img/pes2020/clan-members.jpg) | Clan Members after the owner accepted. |
| ![Clan ranking](img/pes2020/clan-ranking.jpg) | Online Co-op D1: Clan Rankings with the clan. |
| ![Events](img/pes2020/events-list.jpg) | myClub > What's On > Online Challenge Cup lists the operator's event. |
| ![Event details](img/pes2020/events-detail.jpg) | Competition Details of the event. |
| ![Event rating](img/pes2020/events-rating.jpg) | Changes in rating after the event match played to full time. |
| ![Panel event](img/pes2020/events-panel-list.jpg) | A vs COM event created in the web panel while the server ran, listed under its edited name. |
| ![Panel event details](img/pes2020/events-panel-details.jpg) | Its Competition Details: the name and dates set in the panel. |

</details>

</blockquote>

</details>

<details>
<summary><b>PES 2021</b></summary>

![Two PES 2021 clients in the same online match](img/pes2021.jpg)

<blockquote>

<details>
<summary>PES 2021: online play, rankings, co-op and myClub</summary>

| | |
|-|-|
| ![Main menu](img/pes2021/main-menu.jpg) | The main menu, online. |
| ![Following List](img/pes2021/following-list-locked.jpg) | Co-op Settings > Following List: a followed player, locked. |
| ![Ranked Match](img/pes2021/online-myclub-prematch.jpg) | A myClub Ranked Match between two clients, on the game relay. |
| ![Match rewards](img/pes2021/online-myclub-rewards.jpg) | Its rewards: GP for the win and for the loss. |
| ![Last 20 online](img/pes2021/last20-online.jpg) | Last 20 results with the Ranked Match row. |
| ![Group Rankings](img/pes2021/weekly-group-rankings.jpg) | Weekly eFootball League: Division 12 Group 1 with its rewards. |
| ![Season reward](img/pes2021/season-end-reward.jpg) | A weekly season's end: the Group Rankings reward for both players. |
| ![Division change](img/pes2021/season-end-division.jpg) | The winner promoted to Division 11, the other staying in Division 12. |
| ![Co-op room](img/pes2021/coop-room-setup.jpg) | A co-op room set up by a clan's owner. |
| ![Co-op room members](img/pes2021/coop-room-members.jpg) | Two clients in one co-op room, each member's co-op level listed. |
| ![Co-op profile](img/pes2021/coop-profile.jpg) | The CO-OP Profile after co-op matches, with playing styles. |
| ![Courtesy refused](img/pes2021/coop-courtesy-refused.jpg) | A room limited by courtesy rating refusing a player rated C. |
| ![Club House](img/pes2021/club-house.jpg) | myClub's Club House: GP, squad, members, trainers. |
| ![Squad](img/pes2021/squad.jpg) | Squad Management with the server's starter squad. |
| ![Members](img/pes2021/members.jpg) | Members list: cards levelled by training and vs COM. |
| ![Contract](img/pes2021/contract.jpg) | Contract: agents, scouts, managers. |
| ![Records tab](img/pes2021/records-tab.jpg) | Records: last results, weekly league, rankings. |
| ![Achievements](img/pes2021/achievements.jpg) | myClub Records, progress 5/19. |
| ![Inbox](img/pes2021/inbox.jpg) | The Inbox: login bonus GP and coins. |
| ![Login bonus](img/pes2021/login-bonus.jpg) | A login bonus received. |
| ![Outbid](img/pes2021/auction-outbid.jpg) | Two clients: the outbid player's screen updates and his GP comes back. |
| ![Final Round](img/pes2021/auction-final-round-report.jpg) | Two bidders: both told the Final Round has started. |
| ![Auction close](img/pes2021/auction-close.jpg) | The close as each bidder sees it: "Bid Failed" and "Your bid was successful!". |
| ![Follow](img/pes2021/follow-setting.jpg) | After a co-op match: the Follow screen lists the other player with a Follow or Don't follow choice. |
| ![Following List](img/pes2021/following-list.jpg) | Co-op Settings > Following List with the player followed. |
| ![Locked](img/pes2021/follow-locked.jpg) | Lock from the list: "User locked." (Unlock and Remove from Following List also answered). |

</details>

</blockquote>

</details>

## Building from source

You need a current stable Rust toolchain.

```sh
cargo build --release -p pes-server
cargo test --workspace
```

The binary is `target/release/revoserver`. Building the game-file DLLs that
the panel hands to players, running under systemd or in a container, and the
developer tooling are covered in [docs/setup.md](docs/setup.md),
[deploy/README.md](deploy/README.md) and [docs/operations.md](docs/operations.md).

## Configuration

`revoserver.toml` at the repository root is a working example, and
[deploy/revoserver.full.toml](deploy/revoserver.full.toml) lists every option.
[docs/setup.md](docs/setup.md) explains each title's section.

## Contributing and documentation

- [CONTRIBUTING.md](CONTRIBUTING.md) is the contributor guide: the method, the licensing
  rule and how changes are verified.
- [STATUS.md](STATUS.md) is the current state of every title: what works,
  what was observed and what is inferred.
- [docs/](docs/) holds the setup guide, the admin panel guide, per-title
  notes ([docs/titles.md](docs/titles.md)) and the protocol write-ups.

## License

AGPL-3.0-or-later. The full text is in [LICENSE](LICENSE), and `Cargo.toml`
declares it for every crate.

Copyright (C) 2026 lazanet / PLAY-Serbia. [NOTICE](NOTICE) holds the notice and the author
attribution to keep when you redistribute this program or run a modified version as a service.

### What the AGPL means for you

This is a summary, not legal advice; the license text is what counts.

- **Running it for yourself or your friends** needs nothing from you. You can
  use, study, change and host the server freely, for free or for money.
- **Changing it and only using it privately** also needs nothing.
- **Sharing a copy** (a binary, a fork, a container image) means passing on the
  same license: the recipient gets the full source of that exact version and
  the same freedoms, and your changes are under the AGPL too.
- **Running a modified version as a network service is the case the AGPL adds
  to the GPL.** If other people connect to your modified server (players, or
  the web panel's users), you must offer them the source of your modified
  version, for example with a link on the panel or in the server's greeting.
  Hosting an unmodified build carries no such duty beyond keeping the license
  and notices intact.
- **Combining it with other code** into one program makes the whole program
  AGPL. A separate program that only talks to the server over the network is
  not covered.
- **You cannot add restrictions** (no extra "no commercial use" or "no
  redistribution" terms), and nobody can take the code private.
- **The game clients are not covered.** The license applies to this repository
  only. The PES and Winning Eleven games, their data files and their trademarks
  belong to Konami; nothing here includes or licenses them.
- **Contributions** are accepted under the same license.
- **The logo** and the panel's site icon (`/favicon.svg`, a light tile with
  the blue R) are the letter R from the Quick Express font by Gray Graphics
  (freeware; the author's readme allows personal and commercial use and
  distributing work made with the font). The font file is not in this
  repository, and the logo implies no connection to Konami. The panel loads
  the same font from a web-font CDN for the site name (`[web] brand_font_css`)
  and credits it, with the icons and flags, on its public `/credits` page. The
  name stays hidden until the font has loaded, and falls back to a bold italic
  system font only if it fails or takes longer than three seconds.
- **Code from other projects** is never copied, whatever its license, as the
  rules in [CONTRIBUTING.md](CONTRIBUTING.md) require.
