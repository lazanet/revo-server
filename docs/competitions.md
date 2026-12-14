# Competitions in the World

How `pes-world` runs a competition (a "cup") for the key-value titles, and the
rules this project chose where no client says. The record is
`crates/pes-world/src/competition.rs`, the running logic is
`crates/pes-world/src/world/competitions.rs`, and PES 2011/2012/2013 rendering is
`crates/pes-era-keyvalue/src/pes2013_compe.rs`.

## A competition belongs to one title

Titles cannot play each other, so each title has its own copy of every cup it
offers. The Two-Player Cup (id 1) of PES 2011 and of PES 2012 are two records with
the same `compe` and different `title`, each with its own entrants, qualifying
table and bracket. CHOSEN; no client says how Konami scoped them.

- The World keys a running competition by title and cup id. The cup id on the wire
  is unchanged, and a request is answered from the asking connection's title.
- Entry creates the title's copy from the configured offer, so nothing else is
  needed per title. A full copy on one title never shows as full on another.
- Storage keeps one row per title and cup (`competition::storage_key`: a stable
  hash of the title in the high half, the cup id in the low half). The record
  carries its title as text.
- `Event::CompetitionSaved` carries the title.
- Finished competitions carry the title too. Title-holder lists, "my results" and
  the PES 2012 top-menu panel only see their own title's.

### Stored competitions from before the change (OBSERVED 2026-10-20)

The live database had Two-Player Cup entered by two PES 2011 players and shown to
a PES 2012 client as "User Numbers 2/2". On load, storage (`all_competitions`)
attributes an untitled running record from the titles of its entrants' profiles
(`profile_titles`) and rewrites its row under the title's key:

- all entrants of one title: that title's competition, kept as it was;
- no entrants, or entrants of several titles, or entrants with no known title:
  dropped with a warning. An empty cup is created again by the next entry; a mixed
  one could never be played to the end.
- a finished untitled record is attributed the same way when it can be; one that
  cannot stays untitled and no title shows it.

## Qualifying and drawn matches

Each entrant plays `QUALIFYING_MATCHES` (3) qualifying matches against other
entrants; the table ranks by points (win 3, draw 1), goal difference, goals
scored, then entry order; the top half go to a knockout playoff.

A drawn qualifier is a draw in the table (one point each). PES 2011 and 2012 set
extra time and penalties per round and the Qualifying Round has both off, so a
draw stands and nothing is replayed. Entry order as the last tie-break means a
table level on every count still produces a playoff.

The 2026-10-20 record (one 0-0 match, nothing else) was not a lost result: the cup
was waiting for the two entrants' other matches. What can stop a cup for good is
an entrant who stops playing, so:

- IDLE RULE (CHOSEN). A competition whose qualifying has not changed for
  `QUALIFYING_IDLE_SECS` (6 hours; stamped by entry, team and qualifying match,
  checked on the World tick, skipped for leagues that end at a time):
  - full, with at least one match played and a table that fills the playoff: qualifying
    ends with the table as it stands and the playoff is drawn;
  - otherwise full, or with every entrant disconnected: the cup is cancelled, its
    entrants get the "over" push, and the cup takes entries again.
- Operator (`/admin/rooms`, "Stuck competition"): pick the game and cup id, then
  "End qualifying" (same close, refused silently when the table cannot fill the
  playoff) or "Reset" (cancel). `Command::AdminCompetition`.

## What a two-client retail check does

1. Two PES 2012 clients and, separately, two PES 2011 clients (one title at a time).
2. Competition, Two-Player Cup: each title shows "User Numbers 0/2" until its own
   players enter, whatever the other title has entered.
3. Both enter, pick a team, play the qualifying match to a 0-0 draw. The table shows
   a draw for each (1 point). Play the remaining qualifiers; the playoff final
   starts without anyone resetting anything.
4. Leave a full cup with one match played for 6 hours (or use "End qualifying" on
   `/admin/rooms`): both clients get the playoff or the over screen.

## PES 2011 and 2012: the Competition page's three counters

OBSERVED 2026-10-20: after a Two-Player Cup played to its final on PES 2012, Online >
Competition showed "Competitions Entered 0, Competitions Won 0, Knockout phase
Appearances 0". On entering the mode the client sends `CMD_JOIN_COMPLG_MODE`,
`CMD_GET_PLAYERINFO {pid}`, `CMD_GET_COMPLG_LIST` and `CMD_GET_INFORMATIONLIST`.
The counters are not in the cup list. They are part of `CMD_GET_PLAYERINFO`.

READ, PES 2012 `0x602750` (the `CMD_GET_PLAYERINFO` reply parser, a method of the
player-record holder; strings at `0x1459d94` to `0x1459e00`): after `list_num` (+0x5ac) it
loops `list_num` times over the record `compe_list[i]`, reading with the dotted path
`compe_list[i].<key>`:

| key | type | stored at (slot of 0x98 bytes from +0x5b0) | note |
| --- | --- | --- | --- |
| `compe_name` | text, 0x60 bytes | +0x5b0 | copied, not compared |
| `compe_kind` | text, looked up in enumeration 0x0d | +0x634 | must be a name of that table |
| `cup_file_name` | text, 0x20 bytes | +0x611 | |
| `mode` | text, enumeration 0x10 (`NORMAL`, `ML`) | +0x638 | |
| `prize_num` | number | +0x63c | |
| `playoff_num` | number | +0x640 | |
| `join_num` | number | +0x644 | |

Every key is optional (a miss leaves the slot at its default). The same eight keys, in the
same order, are in PES 2011's image (`compe_list[` at `0xef3217`, `join_num` at
`0xef326b`), so one reply serves both. PES 2013's image has `list_num` but this project
sends the list to PES 2011 and 2012 only (`WorldBridge::pes2011`, which `with_pes2012`
implies): its reply is already near the 1024-byte frame limit.

Which key fills which label is INFERRED from the names and the three labels:
`join_num` Competitions Entered, `prize_num` Competitions Won, `playoff_num` Knockout
phase Appearances. The screen code that reads the slots was not found (the slot offsets
appear only in the parser and in an unrelated copier, `0x6bb800`), so how the page picks
among several records (by kind, or summing them) is not known.

### What the server sends

`PlayerInfo::with_competition_counts` (`pes-era-keyvalue/src/playerinfo.rs`) sets
`list_num=1` and one `compe_list` record: `compe_name` "Online Cups", `compe_kind`
`KONAMI_CHAMPIONSHIP` (the kind this server's cups are listed under), `mode` `NORMAL`, and
the three counts. CHOSEN: one record. If a retail check shows zeros while the World has
data, the page is matching a kind other than the one the cups are listed under: the
client asked for `KONAMI_CUP_ONLINE`, so that is the next value to try (a second record,
or the kind changed).

The numbers are `pes_world::competition::counts_of`, filled onto `Profile::competitions`
by `World::profile_as_shown` from the finished competitions kept (the last
`FINISHED_KEPT`, 79, so an older history falls out) and the running ones, of the asking
connection's title only. CHOSEN where the World's notion differs:

- Entered: a place in a competition, not withdrawn from, running or finished.
- Won: the champion of a finished competition; for a league that ended by its clock, the
  leader of its table.
- Knockout phase appearances: the playoff was drawn with the player in it. Getting there
  counts, whatever happened in it.

Retail check, PES 2012, after the cup of 2026-10-20: Xavi (pid 33) Competition page shows
Entered 1, Won 0, Knockout 1; Yara (pid 34) Entered 1, Won 1, Knockout 1. A PES 2011
player sees nothing of it (separate title). Tests: `counts_of` unit tests in
`pes-world/src/competition.rs`, the final of `world/competitions.rs` (both players'
`GetProfileDetail`), and `pes-era-keyvalue/tests/profile_data.rs`.
