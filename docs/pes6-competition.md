# PES6 Competition

PES6's lobby menu has a Competition entry (Join, Result) that this server did
not serve: the client's `0x9100` got a bare status and the screen waited
forever. Read on 2026-10-14 from a dump of the running client (Shollym 2013
build, the `pes6-dump.bin` the message table was read from) and driven against
a probe build on one retail client. The decompiles are in
`competition-*.c`.

A Competition is a scheduled tournament on a server of its own. The lobby
service lists competitions and takes entries (`0x91xx`-`0x94xx`); at its start
the client leaves the lobby, connects to the competition server named in the
competition's detail record, logs in there and speaks the `0x81xx` family.

## The lobby side (`0x9100`-`0x9413`)

All integers big endian. Readers: `0xb79600`/`0xb79690` u32/i32,
`0xb79580`/`0xb795c0` u16, `0xb79550` u8, `0xb79730` a fixed run.

| Request | Body | Replies | Screen |
|---|---|---|---|
| `0x9100` | empty | `0x9101` u32 status, `0x9102` entries, `0x9103` end | Join: the list (READ, OBSERVED) |
| `0x9104` | empty | `0x9105` u32 status | READ only |
| `0x9200` | u32 competition id | `0x9201` u32 status, `0x9202` detail, `0x9203` end | a list row opened (OBSERVED) |
| `0x9300` | empty | `0x9301` u32 status, `0x9302` entry state, `0x9303` end; status `-800` is "not entered" | before and after Join (OBSERVED) |
| `0x9310` | u32 id | `0x9311` u32 status, 16-byte text | READ only |
| `0x9312` | u32 | `0x9313` u32 status | READ only |
| `0x9320` | u32 id | `0x9321` u32 status, `0x9322` u8, `0x9323` end | Join confirmed (OBSERVED) |
| `0x9330` | u32 id, u16 | `0x9331` u32 status, 16-byte text | entry (OBSERVED) |
| `0x9410` | empty | `0x9411`, `0x9412` entries, `0x9413` | Result (READ) |

**`0x9102`/`0x9412` entry**, repeated up to 20 (READ, parser `0xb77b10`; field
meaning OBSERVED on screen with a probe): i32 id, 64-byte name, u32 start
(Unix seconds), u32 end, u8 status, u16 entrants, u16 capacity, 5 bytes, 4
bytes. Status 2 shows "=" (running), 5 a circle (open), 6 an X (closed), 4
nothing; the trailing four bytes nonzero draw the header blue with a gift
icon. Shown as "Number of Players 1/16" and "Start time 11:50 AM ~ 4:00 PM".

**`0x9202` detail** (READ, parser `0xb77cf0`), 122 bytes: i32 id, 64-byte name,
u32 start, u32 end, 5 bytes, then u8 x3 (the second is the status the Join
rule reads, as on the list), u16 capacity, u16 entrants, u8 x2, u16, u16,
eleven u8, a 15-byte text and a u16. The eleven bytes fill the rules table
(Games, Match Time, Chat during gameplay, Time limit, Number of pauses,
Condition, Limit team in use; OBSERVED changing with them). **The 15-byte text
and the final u16 are the competition server's address and port** (READ:
`0xa89a33` passes `net+0x146b8` and `net+0x146ca`, which are `0x14648` + `0x70`
and + `0x82`, to the connect at `0xb67000`; OBSERVED: blank and 0 made the
client dial port 0 in a loop, `192.168.0.149` and 20200 made it connect and log
in there).

**Join rule** (READ, `0xab5640` -> `0xab37b0`): the detail's status byte below
4 says "Preparing. Can participate from 15 minutes before commencement of
Competition."; 4 or 5 asks "Join this Competition?" (OBSERVED); above 5 is
closed. Yes sends `0x9320`, then `0x9330`.

**`0x9302` entry state** (READ, parser `0xb78000`): u8, u32, u8, u32
competition id, u32, u32. With the id of the entered competition the list
shows an arrow on that row and an X on the others (OBSERVED).

## The competition server (`0x81xx`)

OBSERVED: after the entry the client closes the lobby connection, connects to
the detail's address and port, sends `0x3001`, `0x3003`, `0x4100` (answered as
on the main service) and then `0x8102` (empty), and waits on `0x8103`.

READ (senders `0xb72370`-`0xb73370`, parsers `0xb723d0`-`0xb733c0`, dispatcher
`0xb690e0`):

| Request | Body | Reply |
|---|---|---|
| `0x8100` | u32 | `0x8101` u32 status |
| `0x8102` | empty | `0x8103` u32 status, `0x8104` 27 bytes + 202 bytes, `0x8105` end |
| `0x810a` | empty | `0x810b` |
| `0x8110` | u16, u16 n, n x (u16, u8) | `0x8111` u32 status |
| `0x8112` | three groups of (u16 n, n x (u16, u8)) | `0x8113` u32 status |
| `0x8114` | empty | `0x8115` u32 status |
| `0x8120` | u32 | `0x8121` record, below |
| `0x8122` | u32 | `0x8123` per-entry (u16, 28 bytes, u16) |
| `0x8130` | empty | `0x8131`: u32, u16, u8 n (up to 10), n x 68-byte row |
| `0x8140` | u32, u16, u32 | `0x8141`, `0x8143` |
| `0x814a` | empty | `0x814b` |
| `0x8150`, `0x8152`, `0x8156`, `0x8158` | u8 | `0x8151`, `0x8153`, `0x8157`, `0x8159` |
| `0x8154` | u8, 28 bytes, u16, u16 | `0x8155` |

`0x8121`: u32 id, 64-byte name, u16 x3, u8, 48-byte text, u32, u16 x6 (the
last is a count n), then n x (u16, u8).

## Inside a competition (OBSERVED 2026-10-14, probe build)

Answering `0x8102` with `0x8103` (u32 0), `0x8104` (27 + 202 bytes) and
`0x8105` (empty, the end marker the client waits for) moves the client on: it
asks the competition server for its lobbies (`0x4200`), selects one
(`0x4202`), and shows the competition's own menu, headed with the
competition's name: Play game, Ranking, Match results, Network Options, View
data, Group, Exit from Competition, beside "Game join open", "Game join
closed", "Ranking at" and a Team column with one slot per game ("Games 3").
Escape there asks "While the Competition is held, you can return. Return to
Select server?".

- Ranking: a Rank / Player / Points / Games / W / D / L table; with no
  ranking time set it says "Rankings have yet to be determined" and sends
  nothing.
- Match results: `0x8130`; `0x8131` is the player's own line (Rank, Points,
  W, D, L, GD, Points) and up to ten game rows. Four zero bytes show "No game
  data".
- Play game: refused by the client, "Available players has dropped below 7.
  You cannot play any further games.", before any request, when the
  entrant's squad table is empty. See "Teams and the squad" below.
- `0x8104` is two tables (READ, parser `0xb72e80`, used by `0xa58aa2`,
  `0xa55df0` and the team screen `0xaac7e0`): 27 bytes are a bitmap of the
  teams that may be picked, most significant bit first, bit `n` for team `n`;
  202 bytes are each team's cost in stars, indexed by team. Arrival counts the
  teams the bitmap allows and fails the entry with `-830` when there are none.
  OBSERVED: all bits set and every cost 1 lets the team screen pick any club,
  each shown as 1 star against the competition's budget.

With state byte 3 on `0x9302` the client skips `0x8102` and sends `0x8100`
then `0x8120` instead (READ, `0xa89990` states `0xc`-`0x10`): the path of a
player returning to a competition already under way.

## Teams and the squad (READ and OBSERVED 2026-10-14, probe build)

The eleven rule bytes of `0x9202` are stored at detail `+0x6e`, `+0x6f`,
`+0x80`, `+0x190`, `+0x185`, `+0x193`, `+0x191`, `+0x186`, `+0x192`, `+0x194`,
`+0x18f`, in wire order (READ, `0xb77cf0`). The tenth (`+0x194`) chooses where
the entrant's team comes from: 0 is the entrant's own Master League team
(OBSERVED: the client opens "Load Master League Data"), non-zero is a pick of
three clubs within the star budget (OBSERVED: "Select Team", three slots,
"0/5"). Team `0xdd` is the Master League team in the bitmap check (READ,
`0xa55df0` -> `0xa5b940`).

The `0x9331` status decides what entering the competition does (READ,
`0xa58fe9` stores it, `0xa86940` maps it, `0xa954df` acts on it): `-814` sends
a first-time entrant to team registration, any other value to the
competition's menu. The full map of `0xa86940`: 0 -> 0, -800 -> 1, -810 -> 2,
-811 -> 3, -812 -> 4, -814 -> 5, -820 -> 6, -840 -> 7, anything else 8.

Registration (OBSERVED): OK on the team screen sends `0x8112` with three
team ids (u16), three player counts (u16), then each team's players as (u16
player id, u8 shirt number); the client fills the players from its own team
data (READ, `0xa88d00` reading `0xa52480`/`0xa524b0`). A three-team pick of
PAOK, Olympiacos and Panathinaikos sent teams 52, 53, 54 with 23 players each.
`0x8113` with status 0 is accepted; the client then sends `0x8100` (u32, its
profile id) and needs `0x8101` to be a u32 status followed by that same id
(READ, `0xb723d0`: a different id becomes status `-266` and "An error has
occurred", OBSERVED). After that the menu's Team column shows the three clubs.

The squad table (`0x3be9224`, a copy of the record `0x8121` fills at
`net+0x148e0`, 0x810 bytes; READ, `0xa88c30`): u32 profile id, u16 counts at
`+8`..`+0x10` (the last is the number of players, at most 40), 64-byte name at
`+0x12`, selected team index at `+0x53`, three team ids at `+0x54`, 48 bytes at
`+0x5a`, and 40 players of 0x30 bytes from `+0x8e`. Play game counts the
players `0xa5c850` accepts and refuses below 7 (READ, `0xa5c970` at
`0xaaf763`); a player is usable while the byte at `+0x1f` is below 2 and the
game's own player check on the first eight bytes passes. Registration fills it
locally; `0x8121`/`0x8123` refill it on `0x8120`/`0x8122` (`0x8121`: u32 id,
64-byte name, three u16 teams, u8 selected, 48 bytes, u32, u16 at `+0x8c`, four
u16, u16 n, n x (u16 at player `+0x24`, u8 at `+0x1e`); `0x8123`: n x (u16 at
`+0x20`, 28 bytes at `+0`, u16 at `+0x22`)). A table whose first u32 is not the
entrant's own id is taken as the opponent's (`0xa89670`).

Play game (OBSERVED): with 23 players it sends `0x810a`; `0x810b` (u32 status)
completes the wait (READ, `0xa58afc`, slot `0xa1`). The client then rejoins
the competition's lobby (`0x4200`, `0x4202`) and starts a PES6 quick match
(`0x4a00`) with a 30-second timer and the competition's match time (READ,
`0xa88a10` -> `0xa87980`). The server now serves that legacy flow (built from the
parsers; OBSERVED on two clients, see `docs/coverage.md`): `0x4a00` is a qualifying search
(`QUALIFYING_SEARCH`, narrowed by the World to the asker's competition) whose
messages the World wraps in `Message::LegacyQuickMatch` so PES6 renders them on
`0x4a01` (status 0, searching), `0x4a04` (status 0, paired), `0x4a03` (cancel
or end) and, after the client's `0x4a10`, `0x4a11`. The parsers are READ:
`0x4a01`, `0x4a03`, `0x4a04` (`0xb6e280`, `0xb6e320`, `0xb6e370`) read one
i32; `0x4a11` (`0xb6e410`) reads the `0x6031` result record without its
leading status word (u8, i32 id, 48-byte name, i32, 48 bytes, u8, u8, i32, u16,
seven u16, i32, i32, 256 bytes, i32, five u16 triples, 16-byte address, 32-byte
name, u8, u8, u16 port, 16-byte address, u16 port, u16 own port, u8). The
dispatcher sets the status to 0 after a `0x4a11`, so it carries none. The
meaning of the status values is INFERRED from PES5's client. A two-client run
must confirm that both clients leave "Searching", that `0x4a11` is accepted
and that the match starts without a `0x4330`.

## Served, and played on two retail clients (2026-10-14)

`crates/pes-era-fixedbinary/src/pes6_compe.rs` answers both halves from the
World's competitions (`pes_world::competition`), the same state PES 2013's
competitions use, with four cups of 2, 4, 8 and 16 places (CHOSEN, ids
601-604). OBSERVED on two retail clients against this server:

- The Join list shows the four cups with their live entrant counts, the
  detail shows the rules, and Join enters the cup (`0x9331` `-814`) and opens
  the team screen; OK registers the three clubs (`0x8112`) and the World keeps
  the squad. A gate restart keeps both: on return the list shows 2/2 with the
  entered arrow and the menu shows the registered clubs, from `0x8121` sent
  after `0x8102`.
- Play game on both clients pairs them through the legacy quick match
  (`0x4a00`, `0x4a10`/`0x4a11`, narrowed to the entrants' own competition),
  seats them in a room, and the match is played: strip selection, team
  settings, kickoff, full time.
- The room is readied with `0x436f` from each client and no state report, so
  a quick-match room now starts its match when every occupant is ready, the
  owner at home. The return to the menu (`0x4383`) records the match: the
  result screen showed both ratings moved (512 to 511, 488 to 489,
 ) and the stored competition holds the
  qualifying match, 0-0, a draw.

Match results (`0x8131`) lists the asker's qualifying matches from the
World (layout in `pes6_compe::match_results_body`, READ from `0xb72af0` and
the row drawer `0xab14e0`). OBSERVED: "Match 1, PAOK 0 - 0 PAOK, second",
and the client sums the rows into its own line, 1 point and one draw
. The header's u16 and each row's
trailing i32 are sent as zero, meaning not read.

## The end of a competition (READ and OBSERVED 2026-10-14)

The client keeps the competition's phase itself (`0x3beafb0`), from its own
clock against the detail's times (READ, `0xa52b00`): open (5) until the start
plus the detail's first minutes byte, played (6) until the end less the second,
closing (7), and over (8) from the end. A server `0x8001` also sets 8 (READ,
`0xa588db`). Ranking says "Rankings have yet to be determined" before the end.
With `PES6_COMPE_CYCLE_MINUTES=15` (a test knob: cycles of that length instead
of one UTC day) the client inside the competition showed "Competition ended."
at the end and went back to server select.

The lobby's Result menu (`0x9410`) now lists the asker's competition in the
`0x9102` entry layout (OBSERVED: "Two-Player Cup, 2/2"). Opening it shows the
Ranking screen, which still says "Rankings have yet to be determined" and sends
nothing on the game service: `0xab06f0` returns that state when the phase is 8
and the competition is the player's own (`0xa521b0() == 6`, `0xa5b510()`),
and otherwise fetches through `0xaab3b0`/`0xaabad0`, not read; PES6's other
rankings come from the web pages, so that fetch may be HTTP.

## A league, ended by its window (2026-10-14)

PES6's competition is a league: "Games 3" per entrant and a ranking table,
with no bracket screen found in the client. A PES6 entry gives the World the
window's end (`ends_at`), so qualifying draws no playoff, and the first tick
at or after the end finishes the competition with its table as the result
(`World::end_scheduled_competitions`); the next entry starts a new one under
the same id. The client reaches its own "over" phase from the same times.
That the end needs no `0x8001` push is INFERRED: the client derives phase 8
from its clock (`0xa52b00`).

## The in-match reports (READ, static, 2026-10-22)

All of this is read from the PES6 client's dump (senders `0xb72c20`-`0xb73210`,
the match flow `0xa5a1b0`-`0xa5a4ea`, the event handlers `0xa6e3e1`-`0xa6e628`)
and the PES5 client (senders `0x845550`-`0x845ad0`). No run.

None of these requests asks the server for content. Every reply the client
routes (`0x8141`, `0x8143`, `0x814b`, `0x8151`-`0x8159`) has a parser that
reads one big-endian u32 into the status word (`0xb72ca0` and the seven
siblings) and the dispatcher stores it in a numbered wait slot (`0xa58b3d`
onwards). The schedule, standings and playoff notices therefore do not travel
on this family; they are on the `0x9xxx` requests and the ranking page.

| Request | Sent from | Body (wire order) | Meaning |
|-|-|-|-|
| `0x8140` | script step `0xa5c1e0` (wait slot `0x9b`), reached from the match flow state `0xc` at `0xa5a2cb` when the competition mode (`0xa521b0`) is 6 | u32, u16, u32 | End-of-match result. The two u32 are rating points for the two sides, each a float clamped to 0.0 to 40.0 (`0xa5c0e0`, `0xa5c160`, the clamp bounds are the floats at `0xb82ed4` and `0xb8ae04`), computed from the final score by `0xa5aa40`. The u16 is read from `0x3be92b0`, next to the table of registered teams (`0x3be92b2`, stride 0x30); INFERRED to be the asker's slot in it. |
| `0x814a` | script step `0xa5b520` (wait slot `0x9d`), state 8 of the connect sequence (`0xa80346`), entered once the `0x4a11` reply carries status 0 (`0xa80327`) | none | Enter the competition's match. |
| `0x8150` | `0xa63bd0`, from the goal event (`0xa6e44d`) | u8 | A goal; the squad slot of the scorer, `0xff` for none (an own goal passes `0xffff`, `0xa6e485`). |
| `0x8152` | `0xa63d10`, from the same event (`0xa6e509`) | u8 | An assist; the assistant's squad slot. |
| `0x8156` | `0xa63e20`, from the card event, kind byte `0x3bcdc11` equal to 3 (`0xa6e580`) | u8 | A booking of the lighter kind; the client counts it as +1 in a per-slot table. |
| `0x8158` | `0xa63f30`, kind byte 4 (`0xa6e56d`) | u8 | A booking of the heavier kind; the client counts it as +10 in the same table (`0xa6474d`). Which kind is yellow and which red is not read. |
| `0x8154` | `0xa64050`, from `0xa68840` at match end (`0xa6e614`), when the flag at `0x3bdc7e0` is set | u8, 28 bytes, u16, u16 | One summary line: 28 bytes copied from the front of the 0x348-byte record at `0x3bcf630 + (a * 32 + b) * 0x348` for the two bytes at `0x3bdc7e2` and `0x3bdc7e3`, then 7, then a value computed from the record by `0x47e050`. INFERRED to be a per-player or per-pair match summary. |

PES5 sends `0x8140` with the same body and `0x8150`-`0x8158` with the same
layouts (`0x846b20` writes a u8, `0x846c60` a u32, `0x846ba0` a u16,
`0x846ce0` a byte run). It has no `0x814a`. It also sends `0x8142`, which is
`0x8140`'s three values between a u8 and a u8 (`0x846b20`, `0x846c60`,
`0x846ba0`, `0x846c60`, `0x846b20`), from `0x496aef`, `0x496c05`, `0x497bff`,
`0x497db2` and `0x497ecc`; the u32 values are the two words at `0x3b7d1cc` and
`0x3b7d1d0`, zeroed at match start, and the last byte is 1 or a caller
argument. What the two bytes mean is not read.

The client counts these events itself, in six byte tables of 40 slots
(`0x3bebde8`, `0x3bebe10`, `0x3bebe38`, `0x3bebe60`, `0x3bebe88`,
`0x3bebeb0`), one of each pair for the local side and one for the other,
cleared at the start of a match (`0xa5a12f`). A report that does not get sent
(the connection to the competition server is gone) still counts there.

What the status does:

- `0x8140`: any status ends the step. The match flow moves on to its state
  `0xe` for status 0 and for a non-zero status alike (`0xa5a2cb`). No reply in
  7200 frames also ends it.
- `0x814a`: status 0 is a success unless the competition is already over
  (phase 8, `0xa5c470`). A success gives the caller 4 and the client goes on
  to set up the match (states 9 to 12, `0xa80374`-`0xa803bc`). Any other
  status, or status 0 after the end, gives 3 and the client takes the leave
  path (`0xa805d1`).
- `0x8150`-`0x8158`: the status is stored and not looked at again in the
  paths read.

Built: `crates/pes-era-fixedbinary/src/compe_reports.rs` parses all eight
layouts and answers `id + 1` with status 0, or -1 for a body that is not the
layout the client's sender writes. The reply never depends on trust: no
non-zero status is READ to be harmless for `0x814a`, so an honest client is
never given one by a validation failure.

Each client reports only its own side (READ: `0xa63c0e` to `0xa63c38` keep the
opponent's events in a local table and send the rest), so one match gives two
independent accounts. The World (`pes_world::competition_reports`,
`world/competition_reports.rs`) keeps them per match and decides what to
trust. All thresholds are CHOSEN:

- A report counts only from an entrant who plays a qualifying match in play
  (or a result or summary within 60 seconds after its final score). Others
  are logged in the competition's `rejections` (kept 40).
- Slots below 23; `0xff` only for a goal (no scorer named, credited to the
  reporting side, see "Cup match time and the goal slot" below);
  points 0 to 40 (READ); at most 30 goals a side, an assist only after a
  goal that has none yet, 2 lighter bookings and 1 heavier per slot, one
  result per sender, one summary per slot; 80 reports per connection per
  30 seconds. A report that breaks one is refused and rejects its sender's
  side of the record.
- Once the room records the final score, and both results are in (or the
  grace has passed), the record is judged: **rejected** when a side broke a
  rule, **disputed** when a side's goal reports differ from the score or the
  two results are not mirror images, otherwise **agreed**. Only agreed
  records add to the competition's tallies (goals, assists, lighter and
  heavier bookings per profile and squad slot, and matches). Records are
  kept (last 100) with their reason and persist with the competition.
- A match in which neither client reported anything is dropped, not
  disputed.
- An operator can accept (count) or void a record from the admin panel
  (`CompetitionAdmin::AcceptReport`, `VoidReport`).

On the web (`web_competitions.rs`, routed from `web_public.rs`, under
`public_stats`): `GET /competitions`, `/competitions/<title>/<id>` (JSON) and
the pages `/competitions`, `/competition/<title>/<id>`, plus a `competitions`
list and a `disputed` count and note in `/profiles/<id>` and a tallies table
on `/player/<id>`. Every match record is listed with its state (agreed,
disputed, rejected) and the reason in plain words; scorers are shown for
agreed records only. Tallies and the top-scorers list use agreed records only,
and each total says how many records it left out ("2 disputed matches not
counted") with a link to them. The qualifying table is the server's own, from
the scores the rooms recorded, so a disputed report does not move it. Raw
reports and operator actions are on `/admin/competition-reports` only
(CHOSEN layout; accept and void post to `/admin/competitions`).

Not fed to a client: no PES5 or PES6 message in the paths read renders a
tally (the `0x8121` record has five unread u16, `record_body`). That is a
named seam; the tallies are served by the web layer.

Read on 2026-10-22 (PES6 dump, Ghidra project `ghidra-pes6`; PES5 by
`objdump`; no client run):

- **Playoff notices do not exist.** The competition-server pushes the client
  acts on are the ids the router `0xa56000` handles above `0x8000`: `0x8000`
  (phase 5), `0x8001` (phase 8), `0x8002` (sets the unread flag `0x3beafb4`,
  runs `0xa5b4b0`, which arms wait slot 5, and sets `0x3beafa8`, the switch
  that lets `0xa52b00` recompute the phase from the clock), and the u32
  statuses `0x8010`, `0x8011`, `0x811b`, `0x811d`, stored in wait slots. The inner router `0xb690e0`
  sends `0x8001` and `0x8002` to the exit `0xb69962` without calling a parser. None carries a round,
  a bracket or a team, and the phase table has four values (5 to 8, `0xa52b00`),
  none of them a playoff. The World's playoff after qualifying therefore has no
  PES6 message to travel on; the cups stay leagues ended by their window.
  `0x8002` is a server-side "recompute now" for a window that moved, which this
  server has no event for (seam).
- **The "Info as of" hour is the page's own date line.** `0xa53740` returns the
  word at `0x3a8bb58`, and its only users are `0xa94b00` (the date reader,
  `0xa94590` adds it to the parsed line in seconds) and the `0x0006` push at
  `0xa560db`. The word has two literal references in the whole image, both
  reads (`0xa53741`, `0xa560dd`), the address is not inside any table whose
  getter was found (`0xa53700` covers `0x3a8b659` to `0x3a8b8d9`, `0xa53720`
  `0x3a8b8d9` to `0x3a8ba69`), and the dump holds 0 there. READ: nothing in the
  client sets it, so it adds 0 and the header shows the line exactly as the
  server writes it. INFERRED: the one hour seen on 2026-10-14 was the server
  writing UTC for a client whose clock was one hour ahead, not a double zone
  shift. No request carries the client's zone, so the server cannot send local
  hours; this is left as UTC by design (CHOSEN), not a gap.
- **The Master League team path is `0x8110`.** The team screen's OK in that
  path runs the state machine `0xa8a210` (called by `0xaabff0`): `0xa87190`
  loads the registration buffer (`0x3bec1b8` team, `0x3bec1ba` count up to 32,
  `0x3bec1bc` ids, `0x3bec20c` shirts); for team `0xdd`, or `0xde` to `0xfd`,
  `0xa87110` fills it from the client's own Master League slot `0x126`, any
  other team from its club table. State 0 sends `0x8110` (`0xb72450`: u16
  team, u16 n of 1 to 40, n x (u16 player, u8 shirt)), state 1 waits `0x8111`
  (status 0 is accepted), state 2 sends `0x8100` (own profile id, wait
  `0x8101`), state 4 sends `0x8120` (wait `0x8121`). `0xa55df0` accepts team
  `0xdd` only while the detail's tenth rule byte (`+0x194`) is zero
  (`0xa5b940`). Built: [`pes6_compe::OFFERS`] has a fifth cup, 605 "Master
  League Cup", whose detail sends that byte as zero; `parse_squad` already
  read `0x8110` and the squad is stored and handed back on `0x8121` like a
  three-club one (tests `a_master_league_registration_is_one_team_with_the_reserved_id`,
  `only_the_master_league_cup_zeroes_the_own_team_rule`). Not run on a client:
  the "Load Master League Data" dialog was seen (OBSERVED), the `0x8110` that
  follows it and the `0x8121` with team ids `0xdd`, `0xffff`, `0xffff` were not.

## What is open

The ranking screen (see above; `0x8122` is answered with the squad lines only), the Master League team path on a client that has a Master League save (the cup is served and its Load screen reached, see "The Master League Cup and the reports, again"), the cup match time (mapped and OBSERVED as "Match Time 5 min.", see "Cup match time and the goal slot"), bookings, assists and the summary report (none sent yet), the playoff after
qualifying (the World draws it, but nothing PES6 reads is pushed for a round
starting or ending; READ: PES6 has no message for it), the Result entry's own dates (it
shows the current cycle's). Scheduling a competition from the admin panel is built and OBSERVED on two retail clients 2026-10-30 (`docs/coverage.md`). The `0x9104`,
`0x9310`, `0x9312` screens are not reached yet.

## The reports on two retail clients (OBSERVED 2026-10-22)

Two PES6 clients (Shollym 2013 patch) against a gate built from main, in a
fresh state directory, entered the Two-Player Cup, registered three clubs
each, pressed Play game and played the qualifying match at the 5 minute match
time to full time (,
). Result 1-0.

What the server received (gate log, `pes_wire` trace):

| Report | Sender | Count |
|-|-|-|
| `0x814a` enter match | both clients, just before kickoff | 1 each, answered `0x814b` status 0 |
| `0x8150` goal | the client of the scoring side only, at the goal (`0x4375` arrived in the same instant) | 1, body `0a` (scorer slot 10) |
| `0x8140`, `0x8152`, `0x8154`, `0x8156`, `0x8158` | nobody | 0 |

The match returned to the competition menu through `0x4383` on both clients.
The earlier 0-0 draws of the same run (two matches, nothing reported) were
dropped by the World as unreported, as designed.

Agreed or not: the record reached **agreed** (`/competitions/pes6/601`:
`state "agreed"`, score 1-0, scorer bruno slot 10, `countedInTotals` true).
The scorer's goal report matched the room's recorded score and the other
client reported nothing that contradicted it. The tallies show bruno with one
goal, no assists, yellows or reds. `/admin/competition-reports` lists no
disputed or rejected record.

Why no `0x8140` (READ and OBSERVED 2026-10-22, three runs with gdb on one
client). Not the mode: the client sets competition mode 6 itself on entering a
cup (`0xa95451`) and never ran the quick-match setter (`0xa96e69`). The cause
is the client's match state machine (`0xa59e30`, current state `0x3beaf7a`,
target `0x3beaf7b`): states 5, 7 and 9 each wait on `0xa61a70`, which returns
the byte `0x3beb4e8`, for a value of 5, 6 and then exactly 7. That byte is
copied from the session's room phase (`+0x13b78`), which only `0x4344`
(parser `0xb70660`), `0x436e` and `0x6073` write. The result step (state 0xb,
`0xa5a27e`, the call to `0xa5c1e0` that sends `0x8140`) is requested by the
end-of-match event (case 7 of the dispatcher at `0xa6f31x`, `0xa52a10`
through `0xa68890`) but only runs once the machine has got there. OBSERVED:
with no `0x4344` the machine stayed in state 5 through the whole match (event
7 fired at the result screen with current 5, target 11) and `0x8140` was
never sent; with a `0x4344` carrying phase 7 pushed at kickoff, the machine
reached state 10 within the match and both clients sent `0x8140` at full time.

Fix (server): a legacy quick-match pairing that kicks off sends the room
`0x4344` with phase 7 (`Message::MatchSetupAdvanced` with the last step).
Result: both clients sent `0x8140` at 08:11:48, within 10 ms of each other,
with mirrored points (client A 19 and 21, client B 21 and 19; the u16 slot 0),
answered `0x8141` status 0. The match was 0-0. Gdb attached to a client with a
breakpoint on a per-frame handler (state 10, thousands of hits) made both
clients lag out (`0x437b`) twice; the run that counted had no debugger
attached.

A second bug showed up with it: both clients send `0x4377` (state 10)
before `0x4383`, and only `0x4383` fed the qualifying table and the report
judgement, so the match reached neither (the table showed a draw from the
room score, the match record list stayed empty and the reports sat open). The
state report now records the qualifying match too, covered by
`a_goalless_qualifying_match_with_both_results_is_filed_as_agreed` in
`crates/pes-world/tests/quick_match.rs`. That fix was built after the run, so
the 0-0 match above is not itself shown as an agreed record; its result
reports are in the log only.

Confirmed on two clients with no debugger (2026-10-22, 5 minute match, 0-0,
fresh-state gate on a build with both fixes). `0x814a` came from both clients
before kickoff, `0x8140` from both at full time (09:26:13, 45 ms apart), `0x4377`
(state 10) from the first client only, and `0x4383` from both when they left
the result screen. The record reached **agreed** through the state report
(`/competitions/pes6/601`: match 1, bruno v axel, 0-0, `agreed`, counted in
totals) and both entrants' standings moved (2 played, 2 points each);
`/competition/pes6/601` and `/player/1` show it.
No goal and no booking happened: the keyboard inputs from the harness only
move players, so assists, goals and the booking reports (`0x8150`-`0x8158`
except the one goal of the first run) were not sent, and yellow versus red is
still INFERRED. Regression: a plain PES6 Quick Match outside the cup on the
same clients pairs, plays to full time and stores its result (ratings moved on
the result screen, `0x60d0` from both, profile `games` and `draws` counts up).
It uses `0x6020`, not the legacy `0x4a00` search, so it does not exercise the
phase push, which is sent only for a `0x4a00` pairing.

Booking kinds: not settled. No booking happened in the match (a keyboard-driven
test does not foul), so which of `0x8156` and `0x8158` is yellow and which is
red is still INFERRED (the client counts them +1 and +10, the lighter kind
first).

Web pages (saved as fetched, 2026-10-22): `/competitions` (list with the
disputed count), `/competitions/pes6/601` (JSON with the record and tallies),
`/competition/pes6/601` (standings, tallies and match records, state Agreed,
), `/player/1`, `/profiles/1` and
`/admin/competition-reports` (behind the admin login) all returned 200 with
the expected content.

## The Master League Cup and the reports, again (OBSERVED 2026-10-23)

Two PES6 retail clients against a gate built from main, in a fresh state
directory. Cup 605 "Master League Cup" and the Two-Player Cup were both
entered; two Two-Player Cup matches were played to full time.

**Master League Cup.**

- The Join list shows all five cups. A profile can be in one cup at a time:
  after a profile entered cup 601 every other cup showed the cross (cannot
  join) to it, and after a second profile entered 605 only 605 showed the
  arrow. The detail page of 605 shows the rules as served ("Match Time 10
  min.", "Limit team in use ---"); Join opens "Load Master League Data"
 .
- That screen first shows a dialog: "In Network Mode, My Team data for Master
  League is treated the same as Master League Data, and growth stats are not
  applied. Only Member Registration Data is loaded." Then it shows Folder 1
  with 35 slots and an Option button, every slot empty ("--/--/----", "( - KB)"),
  and Return on slot 01 does nothing.
- The client's save folder holds only its option file: no Master League save
  exists on either client. So no team can be loaded, `0x8110` is never sent and
  the cup list keeps its entrant with no team.
- Escape on that screen sends `0x8114` (empty body), the server answers
  `0x8115` status 0, and the client goes back to Select server. Seen twice.
- Open: a client with a Master League save in Folder 1. Expected there: `0x8110`
  with team `0xdd` (INFERRED from the read), `0x8111` status 0, then `0x8100`,
  `0x8101` and `0x8120`/`0x8121`. Playing cup 605 to full time depends on it.

**Two cup matches, reports.** The cup detail shows "Match Time 10 min."; the
matches ran at that time, not the 5 minute value a room offers. The time is
not one of the rule bytes: see "Cup match time and the goal slot" below.

| Report | Match 1 | Match 2 |
|-|-|-|
| `0x814a` | both clients before kickoff, `0x814b` status 0 | the same |
| `0x4377` (state) | first client only: 1 (kickoff), 2 (half time), 3 (second half), 10 (full time) | 10 (full time), first client |
| `0x4375` goal | first client, body `00` | first client, body `01` |
| `0x8150` goal | first client, body `ff`, in the same instant as `0x4375` | the other client, body `ff` |
| `0x8140` result | both clients, 7 ms apart, mirrored points (u32, u16 slot 0, u32: 21,0,19 and 19,0,21) | the same shape (18,0,22 and 22,0,18) |
| `0x4383` | both, when leaving the result screen | both |
| `0x8152`, `0x8154`, `0x8156`, `0x8158` | none | none |

Both records reached **agreed** (`/competitions/pes6/601`: match 1 home 1,
away 0; match 2 home 0, away 1; `countedInTotals` true; both entrants at 3
points). The scorer of both goals is shown as an own goal with no slot,
because the client sent `0xff` and the World labelled `0xff` an own goal. The
label was wrong, see below.

**Bookings.** None happened. About sixty tackle and slide attempts from one
client with each of the eight mapped keys (the game's own key map holds Z, left
shift, Q, E, W, A, S, D after the arrows; D shoots, OBSERVED as a goal) against
an opponent who did not move produced no card on screen and no `0x8156` or
`0x8158`. Assists (`0x8152`) and the match summary (`0x8154`) were not sent
either, in this run or the earlier ones; the summary was not sent at full time
in either match. Yellow versus red stays INFERRED. A foul needs a moving
opponent (a second human playing the ball), which a driven pair does not give.

## Cup match time and the goal slot (READ, static, 2026-10-23)

Read from the PES6 dump (Ghidra project `ghidra-pes6`; no client run). The
getters named here are reached through the client's obfuscated call stubs, so
the screen code that uses them was not found; what each reads is.

**Match time.**

- READ: the `0x9202` parser (`0xb77cf0`) stores the u8 after the entrant count
  at detail `+0x14` and the next u8 at detail `+0x18`. The detail struct is at
  `0x3beafcc`, so they are `0x3beafe0` (read by `0xa5b8c0`) and `0x3beafe4`
  (read by `0xa5b8e0` and `0xa5bb10`). The server has sent 3 and 10 there
  since the first probe, and the screen showed "3 games" and "Match Time 10
  min." (OBSERVED). The earlier belief that the all-2 rule bytes produced those
  texts was wrong: they came from these two bytes.
- READ: `+0x18` is a number of minutes. `0xa5bb10` is a switch on it: 10 gives
  option 1, 15 option 2, 20 option 3, 25 option 4, 30 option 5, and any other
  value (5 included) option 0. OBSERVED 2026-10-23: option 0 is the 5 minute entry. A retail client
  served `+0x18` = 5 showed "Match Time 5 min." in the Four-Player Cup detail
 .
- READ: none of the eleven rule bytes is the match time. Readers found: `+0x6e`
  is tested for zero (`0xa5bb90`), `+0x6f` is returned as is (`0xa5bbb0`),
  `+0x80` is tested for zero (`0xa5bbd0`), `+0x185` is tested for 1
  (`0xa5bbf0`), `+0x190` for zero (`0xa5b960`, called from `0xa87980`), `+0x194`
  for zero (own team, above). The other five (`+0x193`, `+0x191`, `+0x186`,
  `+0x192`, `+0x18f`) have no reader the cross-reference tools could see. Which rule byte is extra time, penalty kicks
  or the limit team is therefore not read; the in-match flags for extra time and
  penalties are separate bytes (`0x3be094d`-`0x3be094f`, tested by the phase
  step `0xa61f70`), not copied from these in any path found.
- Built: every cup announces 5 minutes by default (CHOSEN), and
  `[pes6_competition]` in the server configuration sets a default and a
  per-cup override (`[[pes6_competition.cup]]`, `compe` and `match_minutes`, one
  of 5, 10, 15, 20, 25, 30). A value outside that list is refused at start-up.
  Test `the_detail_carries_the_match_time_in_minutes_after_the_games_byte`.
- OBSERVED 2026-10-23: Competition, Join, the Four-Player Cup's detail shows
  "Match Time 5 min." (and "3 game(s)"), so the option 0 mapping is right.

**The goal slot.**

- READ: the goal event handler (`0xa6e3e0`) takes an event byte: bit 7 is an
  own goal, bit 6 the side, the low five bits the scorer's index in his team.
  For an own goal the side is flipped, so the event is always filed under the
  side the goal counts for, and `0xffff` is passed as the slot. For any other
  goal it looks the scorer up by side and index and passes byte `+0x11` of
  the record it finds; if no record is found nothing is sent.
- READ: the sender (`0xa63bd0`) writes the low byte, and passes
  `0xffffffff` instead while the match phase byte `0x3beaf90` is 4. It sends
  only for the local side; the other side's goals are counted in the local
  tables.
- READ: `+0x11` of the 0x240-byte player records at `0x3bdc980` is the player's
  index in his team's table (the other users index the team's 0x348-byte
  records with it as `side * 32 + index`); `+0x12` is the side. So a filled
  slot is the scorer's squad index, 0 to 31.
- Consequence (READ): `0xff` on the wire cannot mean "own goal", because the
  client sends it for an own goal, for phase 4 and for a record whose byte is
  `0xff`, and always from the side the goal counts for. The World already
  counted such a goal for the reporting side; it now calls it "scorer not
  named" (`unattributed` in the JSON, not `ownGoal`) and keeps no scorer for it.
- OBSERVED: all four goals in the earlier matches (the shooter used D, against
  a stationary human opponent, phase 0 or 1) came with `0xff`. The handler has
  no input to tell a shot key from anything else, so the D key path is not a
  separate case. Why the record's byte was `0xff` there is not established:
  INFERRED that squad indexes are assigned only for a registered squad, and
  these teams were picked from clubs. A cup played with a loaded Master
  League team is the check: its goals should carry a real slot.

## The Ranking fetch (READ, static, 2026-10-14)

The Competition Ranking screen does not use the game service. It fetches the
web page `RankingCup.html` over the client's own HTTP layer (the same one as
Overall and Weekly Rankings), which is why no game-service packet is seen. The
Ranking screen's state function is `0xab06f0`, entered through the wrapper
`0xab0830` (called from `0xa95a28` and `0xa9604e`; the screen constructor is
`0xad0450`).

### What decides the "yet to be determined" dialog

- `0xa521b0` (READ) returns the client mode `0x3be6e14` (9 while the session
  object `0x3a8d048` is absent). Mode 6 is the competition mode, set by the
  mode-select switch at `0xa95430` (`0xa95451`).
- `0xa5b510` (READ) returns `0x3beafac`, the id of the competition the client
  is in. It is written on joining (`0xa86f02`, `0xa89ce5`, `0xa94dbf`) and
  zeroed with the phase by `0xa5b4f0`.
- `0xa5c470` (READ): if `0x3beafb4` is 1 it sets the phase `0x3beafb0` to 8 and
  returns 1; otherwise it returns whether the phase is 8.
- `0xaafd50(sel)` (READ) is true unless `0xa521b0() == 6 && 0xa5b510() == sel`,
  so false means "the player's own competition".
- `sel` is the id the caller passes (`ebx` in `0xab06f0`). The request is
  built at once with `evid = sel`, `offset = 0`, `limit = 1`, `pid` = the own
  profile id (`0xa515c0`, `[0x3a8d048 + 0x4ae0]`) and `flag = 1`; the `limit`
  is the constant 1 pushed by `0xab0830`, so the first fetch asks for one row.

Results of `0xab06f0` (0 pending, 1 and 2 failure, 3 the dialog, 4 show):

1. Before any fetch: own competition and phase 8 (`0xab074a`-`0xab075f`)
   returns 3. Local, no request, nothing the server can change. This is the
   observed lobby Result case if the client still holds the competition id.
2. Otherwise the request goes out (state 0 -> 3 -> 5 in `0xaabb50`,
   `0xaab710`, `0xaab890`) and the screen polls until the state reaches 1
   (loaded, `0xaabad0` returns 3).
3. Loaded, not own competition (`0xab07b2`...): returns 3 unless
   `0xab0520() > 0`, which is the parsed row count `t[1]`. An empty page, or a
   failed fetch (state 6, `0xaab890` default branch), therefore shows the
   dialog.
4. Loaded, own competition: returns 3 only in phase 8; in any other phase it
   returns 4 even with no rows (INFERRED from the branch, not observed).
5. A failed fetch for the own competition returns 1 (phase not 8) or 3.

INFERRED for the observed phase-6 dialog: either the selected id did not equal
`0xa5b510()` (so case 3 applied to the empty page this server serves) or the
fetch failed. The server's web log for `POST .../RankingCup.html` and its
`evid` settles which; it was not looked at.

### The request (READ)

`0xace870` (kind 1, picked by `0xaab690`) formats
`evid=%d&limit=%d&offset=%d&pid=%d&flag=%d` with `limit` clamped to 100, and
`0xace5a0` sends it as `POST <url> HTTP/1.0` to the URL the client holds for
slot `[0,4,1,2,3,5,6][kind]`, which for kind 1 is slot 4, `we10RankingCup.html`
in `pes_service_gate::binary::RANKING_PAGES` (already published on `0x2202`
and already routed by `rank_pages.rs`). The reply must be status 200
(`0xacd250`); header lines of a reply are skipped to the first empty line.

### The reply (READ)

Parsed by `0xacdc40`: three header lines, then exactly `count` records. Blank
lines are skipped; fields are split on the delimiter.

- Line 1, `count/total` (`0xacd3f0`): an optional `<br>` makes the number start
  after it; `count` clamped to 0-100 (stored `t[0]`), `total` (`t[2]`).
- Line 2, title (`0xacd800`): at most 31 bytes, copied to `t+0x0c`.
- Line 3, `a/b` (`0xacda90`): `a` at `t+0x30`, `b` at `t+0x2c`. `a` is the
  player's own rank (`0xab06f0` copies `0xaaff80`, which returns it when it is
  above 0, into the screen word at `[0xa87a00()+0x3f6c0+2]`; 0 or less is
  stored as -1). `b` is the entry count the pager uses (`0xab0010`,
  `0xab0850`) and the number `0xab05b0` compares a rank against.
- Each record is one line of 13 comma-separated fields (`0xacdb20`), read
  into a 0x58-byte row at `t + 0x70 + 0x58*i`; fewer than 13 fields fails the
  page. Field to row offset, with the use found in the getters `0xab0050`-
  `0xab04d0`:

| field | row offset | type | use (READ unless noted) |
|-|-|-|-|
| 0 | `+0x10` | u32 | rank; `0xab05b0` tests it against 1 and against `b` |
| 1 | `+0x20` | u32 | entrant id; `0xab0640` finds the own row by comparing it |
| 2 | `+0x24` | text, 1-48 bytes | name |
| 3, 4, 5 | `+0x00`, `+0x02`, `+0x04` | u16 | read as an array of three by `0xab0190` (index below 3); meaning not read |
| 6 | `+0x06` | u16 | wins (`0xab0250`, under 100) |
| 7 | `+0x0a` | u16 | losses (`0xab0310`, under 100) |
| 8 | `+0x08` | u16 | draws (`0xab02b0`, under 100) |
| 9 | `+0x14` | u32 | goals for (`0xab0430`, under 1000) |
| 10 | `+0x18` | u32 | goals against (`0xab0480`, under 1000) |
| 11 | `+0x1c` | u32 | read as is (`0xab04d0`); meaning not read |
| 12 | `+0x0c` | u16 | read as is (`0xab0140`); meaning not read |

Derived by the client: played = wins + draws + losses (`0xab01f0`, under 100),
points = wins * 3 + draws (`0xab0370`, under 100), goal difference = field 9
minus field 10 (`0xab03d0`, within +-999). The row count the client keeps for
the page is the number of record lines it read, `t[1]`.

### What the server must do (INFERRED from the above)

Serve `we10RankingCup.html` for the `evid` of the competition from the
World's qualifying table instead of an empty page (it is served since,
see the next section): a header `n/total`, a title, `a/b` with `a` the asker's `pid`
rank (0 if absent) and `b` the number of entrants, then `n` records of 13
fields as above, with `n` at least 1 and no more than 100, at most 99 for
wins, draws, losses and their sum, and under 1000 for goals. The first fetch
has `limit=1`, so a page of one row (the asker's own, or rank 1) is enough for
the screen to open; later pages (offset, up to `limit` 100) come from the
pager. Open: which id `evid` carries (log it), the meaning of fields 3-5, 11
and 12, how the list view pages beyond the first fetch, and the phase 8 case
(1 above), which only changes if the client no longer holds the competition
as its own when the Result menu opens it.

### The page served, and what a client did with it (OBSERVED 2026-10-14)

`we10RankingCup.html` now carries the competition's qualifying table
(`rank_pages::cup`). The client inside a running competition asked for it
twice, `evid=601&limit=1&offset=0&pid=3&flag=1` and then
`evid=601&limit=100&offset=0&pid=3&flag=0` (`evid` is the competition id).
Traced: the first fetch completed (`0xaabad0` returned 3), `0xaafd50` returned
0 (own competition), the phase was 6, so `0xab06f0` took its show path. The
screen still showed "Rankings have yet to be determined" and "Info as of ---":
the refusal comes after it, from the list view (`0xab0850`/`0xab08b0` and the
second fetch), not read yet.

### Why the list stayed empty: the date line (READ, static, 2026-10-14)

The refusal is not in the list view's own code; the list view only reads two
numbers that the page gate zeroes.

- The list screen object (`0x3b2b4c4`) is filled by `0xad0660` through
  `0xad0580` from a table of getters: object `+0x1c` = `0xaaff40`, `+0x20` =
  `0xaaffd0`, `+0x24` = `0xab0520`. `0xaaff40` returns page `t[2]` (the
  `total` of `count/total`) and `0xab0520` returns `t[1]` (the record lines
  read), but each only when `0xaafe30() == 1`; otherwise 0.
- `0xad0b90` (the screen's per-frame step, entered from `0xab0980`): state 0
  with `[obj+0x1c] == 0` moves to state 1 and posts `0x8c008005`; state 1 calls
  `0xad0b40`, which raises dialog `0x1fb000d` (`0x1fb0072` when `[obj+0x50]`
  is set). That is the observed "Rankings have yet to be determined". With a
  nonzero total it goes to state 10 and draws the list (`0xaec970`).
  `0xab0850` (called from `0xab0980`, `0xab08b0` with -3) only checks that the
  last row index lies in the loaded window `[obj+0x20, +0x24)` and otherwise
  arms the next 100-row fetch (`obj+0x3c`, flag `0x3b2b4cc`); it returns 1 for
  an empty page. It is not the refusal.
- `0xaafe30` is true unless mode is 6 and the request's `evid` is the client's
  own competition (`0xa5b510`). For the own competition it needs
  `0xaafd80() > 0` and `0xa88640() + 900 <= 0xaafd80()`.
- `0xaafd80` reads **line 2 of the page** (`t+0xc`, the "title") with
  `0xaab3f0`: the string must be under 20 bytes, and up to six integers are
  taken with `strtol`, skipping one separator character each. They are year,
  month, day, hour, minute, second; `mktime` gets year-1900, the month
  **unadjusted** as `tm_mon`, and the rest. `"Competition 601"` parses to all
  zeros, `mktime` fails (-1), the gate is false, total and count read 0.
- `0xa88640` is the u32 at `+4` of the session's copy of the `0x9202` detail
  (`0xa870d0` copies 0x298 bytes from `net+0x14648` to `base+0x3f1a4` on
  `0x9203`; `0xb77cf0` stores the stream's third item, the competition start
  as Unix seconds, at `+4`). So the own competition's ranking is hidden until
  15 minutes after its start, and the page date is how the client knows the
  data is that recent.
- The "Info as of" header comes from the same line: `0xaafe80` converts it
  with `0xa94b00` (fixed positions as in `rank_pages::stamp`, plus the zone
  offset `0x3a8bb58`) and `0xaaff00`/`0xaaff20` hand the fields to the header.
  Not ready gives -1 and the header shows `---`.
- `flag` (1 on the first fetch, 0 on the second) is not read by the parser
  `0xacdc40`; the layout does not depend on it.

Fix: `rank_pages::cup` now sends the request time, `YYYY/MM/DD HH:MM:SS`, as
line 2 (the competition title is dropped; nothing reads it as text). The
gate's month quirk makes the parsed time about a month later than the real
clock, so it passes from the competition's start on; a client run should show
the list and a real "Info as of" date.

### The Ranking screen on a retail client (OBSERVED 2026-10-14)

With the date line, the Ranking screen inside a running competition lists the
qualifying table: player1 first (crown) and second second, each 1 point,
1 game, 0 won, 1 drawn, 0 lost. "Info as
of" showed 8:25 while the client's clock read 9:25, so the date line is read
one hour behind the client's local time; whether the line should carry local
time or the client's zone offset is applied twice is not read.
