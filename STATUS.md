# Status

Last updated 2026-11-20. The dated history is kept in the project's development log, not in the public tree.

What works per title, how it is known, and what is open. Detail per title is in [docs/titles.md](docs/titles.md), per-feature evidence in [docs/coverage.md](docs/coverage.md), protocol write-ups in [docs/](docs/).

## How to read the evidence words

| Word | Meaning |
|---|---|
| OBSERVED | A retail client or a captured session showed it: a screenshot, a log, a stored record or a byte-exact replay. |
| READ | Taken from the client's own binary or data files. Ranks above recorded traffic, which shows what a client tolerates, not what it reads. |
| INFERRED | Concluded from READ or OBSERVED facts with no direct check. |
| CHOSEN | A value this project picked because nothing establishes the original's. |

The machine-checked claim per title is the `Support` enum in `crates/pes-proto/src/title.rs`; the server prints each title's caveat at start-up.

| Support | Meaning |
|---|---|
| Verified | Every applicable mode was run on retail clients; the caveat names what was not tried. |
| Implemented | A retail client got part of the way. |
| FramingOnly | Frame layout and login are implemented and tested; no retail client has run it. |
| Hypothesised | Guessed from other titles. |

## Fixed-binary era

| Title | Support | Works (OBSERVED on retail clients) | Open |
|---|---|---|---|
| PES4 / WE8 | Verified | Direct-IP style match via the panel's seat page; two clients in one match. | No lobby, rankings or friends in the game. |
| PES5 | Verified | Login, lobby, rooms, quick match, rankings, friends, mail, cups, divisions. | `docs/pes5-pes6-parity.md` |
| PES6 | Verified | As PES5, plus communities, 2 vs 2, Competition menu to a result. | `docs/pes5-pes6-parity.md` |
| WE9, WE9 LE, WE2007 | FramingOnly | Shared handlers covered by automated tests. | Never run on a client. |

## Key-value era (PES 2008 to PES 2014)

| Title | Support | Works (OBSERVED on retail clients) | Open |
|---|---|---|---|
| PES 2008 | Verified | Login, rooms, quick match, rankings, divisions. | No friends or mail in the game. |
| PES 2009 | Verified | Login, lobbies, rooms, quick match, friends, mail, rankings, divisions. | No communities or cups in the game. |
| PES 2010 | Verified | As 2009, plus 2 vs 2. | |
| PES 2011 | Verified | Rooms, quick match, 2 vs 2, communities, Competition, friends, mail, rankings, Master League Online. | Competition: entry and qualifying only. |
| PES 2012 | Verified | As 2011, plus community leagues and a Two-Player Cup played to a result. | |
| PES 2013 | Verified | Ranked quick match (1 vs 1, 2 vs 2) over NTL to a stored result, rooms, communities, cups, friends, Master League Online. Reply formats READ from the client (`docs/pes2013-bringup.md`). | Online Record's last five teams built, not run. PC client has no mail, user search or block list. |
| PES 2014 | Verified | Friendly and ranked rooms, quick match, Team Play via the game relay, Online Competition, Master League Online. | Team Play with short taps: 2 of 4 matches reached full time, 2 ended in SYNC_FAILED. |

## Message-pack era (PES 2015 to PES 2021)

| Title | Support | Works (OBSERVED on retail clients) | Open |
|---|---|---|---|
| PES 2015, PES 2016 | Verified | STUN and gate, Terms, Steam login, room matches, Quick Match and divisions with rating change, Team Play (three clients), Online Competition, myClub VS COM. | No communities, clans or Master League in the game. |
| PES 2017 | Verified | Login, Terms, quick match, rooms, Team Play, Online Competition qualifying, rankings, myClub VS COM. | Some rows READ, not run (`docs/key-value-exits.md`). Manager Info skills built from READ decoders, not seen on a client. |
| PES 2018 | Verified | Login, rooms, quick match, divisions, follows, clans, Online Competition, myClub creation and VS COM. | myClub events built from command lists, not run. |
| PES 2019 | Verified | As 2018, plus myClub Ranked Match, events, Agent and manager markets. | Tournaments built, not run. |
| PES 2020 | Verified | Rooms, quick match, divisions, clans, follows, myClub events and Ranked Match, manager hire. | No competition league in the game. |
| PES 2021 | Verified | Quick match to a full 90 minute peer-to-peer match, results surviving a restart, clans, divisions, Matchday, co-op, Team Play 11 vs 11, myClub including auctions, Live Update. | Default myClub agents and store products built, not run (`docs/pes2021-*.md`). |

PES 2015 and 2016 share gate port 15800 and PES 2017 to PES 2021 share 10000; one listener per port tells the titles apart per connection (`docs/networking.md`).

Signed login for the Steam titles: the server verifies an Ed25519 `NSID2` ticket against keys bound to the Steam id and binds a key from an `NSID2B` first-use ticket. Once an id has an active key a plain claim for it is refused. BUILT with the spec's test vectors; no client sends these tickets yet ([docs/admin.md](docs/admin.md#signed-login-pes-2017-to-pes-2021-and-fl27)).

`GateInfo.php` gets a minimal `200` text reply for PES 2017 to PES 2021 (READ from the FL27 client, INFERRED for the others); other titles get `501` ([docs/networking.md](docs/networking.md)).

## Played over the internet

Two retail clients against a server in registered auth mode behind a TLS front played to full time, with the result stored: PES5, PES6, PES 2008 to PES 2021. PES 2021 went through the TURN relay and needs continuous pad input or the client calls the match off for inactivity. PES 2018 ran as a non-Steam copy; the Steam copy faults at its own start-up. WE9, WE9 LE and WE2007 have not been run.

## Cross-cutting

| Area | State |
|---|---|
| Accounts, panel, admin | Implemented, tested, used by retail-client runs for every title (`docs/admin.md`). Sign-up by invite code or admin-created. |
| Shared ports | One set of account, menu, lobby and chat ports serves every title; a `[[titles]]` entry with `enabled = false` is not served. A title seen on the gate is remembered across restarts (`docs/networking.md`). |
| Idle limit | A player whose room is in play is not dropped for silence on the lobby connection. |
| Hostnames | `rewrite_suffix` in `pes-dnshook.toml` maps a game's HTTP host to a wildcard-certificate name (`tools/dnshook/README.md`). |
| Load and limits | A PES 2013 lobby of 500 players took about 39 MB (`docs/load-testing.md`). A connection whose peer stops reading is closed after 60 s. Panel downloads: burst of 24 per address, then one per 5 s. `LimitNOFILE=65536`. |
| Not yet run on a client | PES 2013 Online Record `teamLog` and PES 2017 Manager Info skills: built and unit-tested, PARTIAL in `docs/coverage.md`. |
| Persistence | SQLite; a restart left accounts and settings intact on a retail client (PES 2021); storage tests cover every title. |
| Relay, STUN, game relay | Implemented; loopback load numbers in `docs/networking.md`, `docs/konami-game-relay.md`, `docs/konami-turn.md`. |
| Security | `docs/security.md`: panel TLS, registration hardening, fuzz targets in `fuzz/`. |
| Client hook | `tools/dnshook` redirects a client's name lookups, ports and registry reads without editing system files. |
| FL27 | `tools/fl27-online` rewrites two of the player's own packs so FL27's menu (a PES 2021 total conversion) is a superset of retail's and FL27's. OBSERVED on the deployed server: menu, login, Online Divisions, and a Quick Match through the game relay played in sync for 36 minutes before the test was stopped. Open: the result at full time; myClub and Statistics tiles need retail's layout (`docs/fl27-online.md`). |

## Method and known weak points

- Where the client has been READ, the client wins and recorded traffic is excluded from scoring by name (`crates/pes-era-keyvalue/tests/wire_reply_scoring.rs`).
- Silence is the failure this protocol family cannot diagnose. Guards: `pes-era-fixedbinary/tests/silence.rs` and `pes-server/tests/startup.rs`.
- Wire captures are not in this tree. Tests that read one print `skipped: capture ... not present` and pass.
- Open work per title is listed above and in the per-title docs; per-feature grades are in `docs/coverage.md`.
