# FL27: PES 2021's online modes, restored for RevoServer

FL27 (SP Football Life 2027) is a total conversion of PES 2021. It ships its
own executable, built from a PES 2021 release, and its own data packs. It has
no online menu. `tools/fl27-online` puts PES 2021's eFootball tile back where
the retail game has it, and the game then plays online against a RevoServer.

## How FL27 turns online play off

READ, 2026-11-03, by comparing FL27's packs with a retail PES 2021 install,
with pes-editing-studio's `cpk.js` and `str21.js`:

- The executable still holds PES 2021's online code. Its gate selection is
  Konami's own: the host getter reads `pes21-x64-gate.cs.konami.net` unless a
  check file names another, and the port getter returns 10000.
- The online flows are still in the packs (`common/script/flow/Online/...`).
- The top menu's flow scripts point the online entries at FL27's own screens:

  | Script, in `Data/dt16_all.cpk` | Event | Retail target | FL27 target |
  |---|---|---|---|
  | `TopMenu/TopMenuModeInit.json` | `1_mode_online` | `Online/Login/LoginFlow` | `TopMenu/TopMenu` |
  | `TopMenu/TopMenuNew.json` | `07_rankmatch` | `TopMenu/TopMenuModeInit` | `Option/SysSettings/Lang/MenuCommentary` |
  | `TopMenu/TopMenuNew.json` | `08_online_coop` | `TopMenu/TopMenuModeInit` | `Option/SysSettings/MenuSound` |
  | `TopMenu/TopMenuNew.json` | `11_quick` | `TopMenu/TopMenuModeInit` | `Option/OpSoundTrack` |

  FL27 reroutes other online slots the same way (`06_myclub`, `09` to `14`,
  `18_info`, `20_onlinesettings`, `26`, `31`), and its own `dt00_x64.cpk`
  sends the start-up Konami ID login (`Intro/IntroLoginFlow.json`,
  `1_konamiid`) to the top menu.
- Its string table (`eng/string/all.str` in `Data/dt20_eng_x64.cpk`) renames
  the same entries in place: `TermpesC#309`, retail "eFootball", reads "Audio
  Controls", and `TermpesC#294` to `#296` (Quick Match, Online Divisions,
  Online Co-op) read "Music", "Commentary" and "Volume Settings".
  `Mdsl1T#395` is the tile's caption.

So the online entries never moved. They sit in their retail places, under
other names and routes.

## What the fix changes

The menu becomes a superset of retail's and FL27's. READ from both installs'
flows and string tables:

- Every top-menu route FL27 changed goes back to retail's: the 26 events in
  `TopMenu/TopMenuNew.json`, `TopMenu/TopMenuModeInit.json`,
  `TopMenu/TopMenuOptionSub.json`, `Option/SysSettings/Menu.json` and the
  Back buttons of `Option/SysSettings/Lang/MenuLanguage.json` and
  `MenuCommentary.json`. Besides the online modes this repairs stock routes
  FL27 had cut: Replay Gallery and Credits led back to the top menu, Options
  quit the game, Live Update opened the options and Theme did nothing.
- Every entry FL27 renamed onto one of those routes, or hid by blanking its
  label to a single space, gets its mode's name back: the eFootball tile and
  its caption, myClub, Quick Match, Online Divisions, Online Co-op,
  Matchday, Online Tournament, the Friendly Match, Team Play and Online
  Match lobbies, Online Stats, Online Information, Online Settings, Replay
  Gallery, Options and Apply latest Live Update (19 strings).

Every screen FL27 had put on those entries is a stock screen with a stock
route, which stays reachable:

| FL27 entry | Screen | Stock route |
|---|---|---|
| Training | the tutorial | the Tutorial entry, unchanged |
| Commentary, Menu Language | commentary and in-game text language | Settings, Language |
| Volume Settings | sound settings | Settings, Sound, unchanged |
| Music | the soundtrack | Options, Soundtrack |
| Load Replay | replays | Options, Replay Gallery (below) |
| Game Options | the options | Options |
| Crashout! | quit | Exit, unchanged |

FL27's menu has no visible Replay Gallery entry (READ: walked on a client),
so its replays lived only on the slot that is the Friendly Match Lobby again.
Options' Help entry (`05_xb1help`) is an Xbox one that leads back to the top
menu in retail and FL27 alike; it becomes Replay Gallery. A menu flow names
each entry's label in its `string.choice` list, so that entry's label id is
changed there (`ALL1_C_048`, the shared "Help", to `TERMPES_C_169`), not the
shared string.

FL27's own names stay where its routes were not changed (Statistics reads
"Gallery", Data Pack Update "Update"), and so do its tiles and their
captions apart from the online one. The labels' text is each mode's name;
the online tile's caption is this project's wording.

OBSERVED, 2026-11-03, on a client with the two DLLs below and nothing else
changed, walking every tile: Football Life 2027 lists Local Match, Match
(World Cup), Co-op, Random Match, Versus, League, Cup, Friendly Match Lobby,
Team Play Lobby and Training; eFootball lists Quick Match, Online Divisions
and Online Co-op; Settings lists Edit Mode, Apply latest Live Update, Online
Settings, System Settings (with Audio Settings and Language Settings),
Options (with Soundtrack, Record against AI, Credits and Replay Gallery,
which opens the replay list) and Exit Game. Not reachable yet: myClub,
Matchday and Online Tournament. Their labels are back, but FL27's eFootball
tile shows three entries, and how many a tile shows is not in these flows
(it is set by the menu layout or the executable, not read).

With the first version of this fix (the eFootball tile's three
entries): the fourth tile reads "eFootball", "Play other users online.", and
lists Quick Match, Online Divisions and Online Co-op. From them the client
took the gate sequence, the Country/Region list, the Terms of Use, logged in
(it reports `patch_version` `27.1.00`), created its user data and reached the
Online Divisions menu. Inside the online screens some labels show as
`@@name`: FL27 dropped those strings, and the fix does not supply them.

OBSERVED: two FL27 clients played a Quick Match through the game relay, in
sync (`STATUS.md`, `docs/titles.md`). The result at full time was not checked.
FL27's player database is not retail's, so an FL27 client can only be matched
with another FL27 client, and myClub's catalogue, which a server builds from a
retail install, does not match FL27's players.

## The Steam id each install logs in with

FL27 ships its own `steam_api64.dll`, which reads the player's Steam id from
`SteamID` in the game folder's `sys.ini` (READ: it imports
`GetPrivateProfileStringA` and holds the strings `sys.ini` and `SteamID`).
FL27 ships that line as `SteamID=2027`, so every install logs in as Steam id
2027 (OBSERVED, 2026-11-03: two clients each sent `username` `7eb` and
`steamid` `2027`). That is outside the Steam id range, so the server files
each login under a hash of the request instead: a new player on every launch.
And a client that names itself by its own id disagrees with the server about
who it is: one of two paired clients then asked for its game relay under
`pid` 1, was told `P2P`, never reached the relay, and both failed
`CMD_SET_GAMERELAY_CHECK_RES` with `ER_MATCHING_RETRY` (OBSERVED, the same
day).

`fl27-online.dll` answers that read itself. The id is, in order:

1. `DNSHOOK_STEAM_ID` in the environment (two instances on one machine);
2. `steam_id` in `pes-dnshook.toml`, the hook's own setting;
3. otherwise one generated per Windows account and kept in
   `%LOCALAPPDATA%\RevoServer\fl27-online\steam_id.txt`.

Each must be an individual Steam id (top 32 bits `0x01100001`, so 765611…).
These are the hook's own settings, so the id it reports to the game's
`GetSteamID` and the one FL27's Steam DLL reads are always the same. Empty
means not set, as it does for the hook.

OBSERVED, 2026-11-03, two clients with `76561198000000042` and `…043`: each
login sent the hex of its id (`1100001025e4c2a`), the server filed them under
those ids, both reached the game relay, and the two played a Quick Match in
sync through it to 32 minutes (not to full time, so the stored result is not
yet checked).

## The top menu's tiles

FL27's own top-menu layout (`common/menu/general/topModeSelectDMM.bin` in
`Data/dt11_x64.cpk`) has five tiles where retail's has seven: it drops myClub
and Statistics (OBSERVED, swapping retail's layout in brings them back, in
FL27's theme). How many entries a tile lists is not set there: retail's
layout also lists three under eFootball. The layout is an AP2 movie inside a
TXP2 package, which nothing here decodes yet.

A build given retail's layout as `tools/fl27-online/vendor/topModeSelectDMM.bin`
(the stored entry from a retail `Data/dt11_x64.cpk`) embeds it, and the DLL
then also rewrites `Data\dt11_x64.cpk` with it. The file is the game's own
data: it is never committed and the published builds do not carry it.

## How it is applied

`fl27-online.dll` is loaded by the resolver hook from a `[[load]]` entry (see
`tools/dnshook/README.md`), from the hook's `DllMain`, so it is in place
before the game opens its first pack. It points the executable's `CreateFileW` and
`CreateFileA` imports at itself. When the game opens `Data\dt16_all.cpk` or
`Data\dt20_eng_x64.cpk` for reading (it opens them as `.\Data\...`), the DLL
builds a patched copy of the player's own file once, in
`%LOCALAPPDATA%\RevoServer\fl27-online`, and hands the game that copy. A copy
is rebuilt when the source file's size or modification time changes, or when
the DLL's patches do. Nothing from the game ships with the DLL, and the game
folder is not written to. If a copy cannot be built, the game reads its own
file and the DLL logs why to `fl27-online.log` beside it (or in the cache
folder when the game folder is read-only).

The archives are rewritten with `pes_gamedata::cpk_write`, a port of
pes-editing-studio's `cpk.js` `writeContainer`, and the string table with
`pes_gamedata::str21`, a port of its `str21.js`. FL27's packs keep the table
of contents after the content, with entry offsets counted from
`ContentOffset`; both the port and the readers (`pes_gamedata::cpk`,
`tools/cpk-list.py`) take the offset base as `min(TocOffset, ContentOffset)`.

## Installing

A server's account panel offers an FL27 download beside PES 2021's when its
`[web] fl27_dll` names a built `fl27-online.dll`. It needs the same linked
Steam account as PES 2021's. The zip holds `dinput8.dll`, `fl27-online.dll`,
a `pes-dnshook.toml` and a README. The toml is PES 2021's, with the linked
`steam_id` and the `[[load]]` entry below, and its PES 2021 `[[server]]`
entry is scoped to `FL_2027.exe` as well as `PES2021.exe`. So the player
logs in as their own linked account. Extracting the zip beside `FL_2027.exe`
is the whole install.

OBSERVED 2026-11-03 against a deployed server: the panel's zip, extracted
beside `FL_2027.exe`, gave the 7 retail tiles; the eFootball tile went through
Country/Region, Terms of Use (each document opened, then the box) and Live
Update to the Online Divisions menu, and the server logged `CMD_AUTH_STEAM` with
the account's linked id and `CMD_LOGIN` `NOERR` under it. The game also looks
up `ntl.service.konami.net` and `ntlus.service.konami.net`, which the PES 2021
configuration did not redirect then, so they reached Konami. The panel's PES
2021 configuration now blocks them, with `ntleu`, `ntljp` and `info`
`.service.konami.net`: with them unresolvable (a loopback-only test network)
login, the menus and a Quick Match all worked (OBSERVED).

OBSERVED 2026-11-04 against the same deployed server with two clients, one
on a Steam-linked account's zip and one on a test account's zip with a made-up
Steam id: Quick Match paired them, both went through the server's game relay,
and the match played in sync to 36 minutes, when the test was stopped.

By hand, into the FL27 folder, beside `FL_2027.exe`:

- `dinput8.dll`: the resolver hook, from the `pes-dnshook` download;
- `fl27-online.dll`;
- `pes-dnshook.toml`: a PES 2021 configuration for the server (the panel's
  download for PES 2021), plus

  ```toml
  [[load]]
  dll = "fl27-online.dll"
  exe = ["FL_2027.exe"]
  ```

Optionally `steam_id = "765611…"` in `pes-dnshook.toml`; without it each
Windows account gets a generated id.

`fl27-online-patch <FL27 Data folder> <out folder>` writes the same copies
on any platform, for checking a player's files without starting the game.

Build: `cargo build --release -p pes-fl27-online --lib --target
x86_64-pc-windows-gnu`, then rename `pes_fl27_online.dll` to
`fl27-online.dll`.
