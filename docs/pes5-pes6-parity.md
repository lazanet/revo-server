# PES5/PES6 gaps

The target is complete PES5/PES6 server behaviour. "Complete" means the same
behaviour for every request, not only an answer on the same ids. Counting answered ids said this server was already
complete; two real PES6 clients on 2026-09-29 showed it was not, and a
handler-by-handler audit (2026-09-29) found the rest. The 2026-10-05 re-audit
("Superset re-audit, 2026-10-05", at the end) holds the current gap list.

A fact not marked READ or observed is inferred: evidence of what a client
tolerates, not of what it reads. Where a real client settled a point, that is
said.

## Superset status, 2026-10-21

Fourth pass. The feature list is the union of the 2026-09-29, 10-05 and 10-16
audits (every PES5/PES6 server behaviour identified; ids G-*), the
client message tables (`corpus/pes5/reference/message-table.txt`: 66 ids
sent, 140 routed; `corpus/pes6/reference/message-table.txt`: 136 sent, 275
routed) and `docs/coverage.md`. `tests/gap_report.rs` was re-run for this
pass: every id either client sends is answered by the World, a direct reply
or a named seam, and the server sends no id the client does not route except
`0x3032` and `0x4505` on PES6 (harmless, listed in `UNROUTED`).

Status words: OBSERVED (a retail client), READ (the client's code, no run),
BUILT (implemented from inferred or read facts, no client check).

| Feature | PES5 | PES6 | Evidence |
|-|-|-|-|
| Login with CD key, token, account linking, user cap, bans (address, prefix, expiry), maintenance mode, access log | OBSERVED | OBSERVED | `0x3001`-`0x3003`; G-P5-15/16/22, G-P6L-6/7/20, G-ADM-1/2/15/20/53 |
| Server notice, news, localized messages, daily date line, broadcast, scheduled shutdown | OBSERVED | OBSERVED |; G-ADM-14/16/39 |
| UDP/STUN test, address auto-detect, split horizon, RTT responder, echo | n/a | OBSERVED | G-ADM-23/24/40/56/57 |
| Profiles: create, select, edit, comment, favourites, recent teams, medals | OBSERVED | OBSERVED | G-P6L-1/2/4/22/28 |
| Lobbies: list, join, user count, continent/GeoIP lobbies, runtime edit, unique names, training lobbies | OBSERVED | OBSERVED | G-P6L-23/26, G-ADM-12/13/32, G-RANK-19 |
| Chat: lobby, room, private, whisper by name, team/group channels, history, banned words, in-game admin commands | OBSERVED | OBSERVED (group/team BUILT) | G-P5-13/14, G-P6L-9/10/12/24, G-P6L-27 |
| Rooms: create, join, password, leave, owner change, rename, match time, settings | OBSERVED | OBSERVED (password BUILT) | G-P5-18/25, G-P6M-3/4/5 |
| Room owner tools: hand over, remove from match | n/a (client has none) | BUILT | `0x4349`, `0x434d`, `0x4380` |
| Matches: team select, ready, kickoff, goals, clock, result, play again, 2 vs 2 | OBSERVED (1 vs 1 only) | OBSERVED (2 vs 2 PARTIAL) | G-P5-4/5, G-P6M-1/2/15 |
| A match setup that loses a player: the survivor is told and leaves the setup | BUILT (`0x4375`) | OBSERVED for quick match (`0x60c0`), BUILT for rooms (`0x437e`) | READ `0xa5883d`; quick match leave requests `0x60c2`/`0x60f0` BUILT |
| Spectating | n/a | PARTIAL | three clients, 2026-10-14 |
| Disconnects: scoring, discard, walkout arbitration, lag-out, PIN, sanctions | OBSERVED | BUILT | G-RANK-6/7/12, G-P6M-8/9 |
| Quick Match: pairing, play, result, cancel, partner leaves | OBSERVED | OBSERVED | `0x4a00`/`0x6020` families |
| Friends, blocks, mail (inbox, outbox, mark read, delete), player search, status | OBSERVED | OBSERVED | G-P5-7..10, G-P6L-5/18 |
| Rankings: Overall, Weekly, Division pages, forecast, points rules, ladder, performance, categories, quintiles, seasons | OBSERVED | OBSERVED | G-RANK-1..20 |
| Cups and medals, cup administration | BUILT | BUILT | G-RANK-5, G-ADM-26 |
| Groups / communities (26 `0x50xx` requests) | n/a | BUILT (`0x5087`, `0x5089` post effect open) | `docs/pes5-pes6-parity.md` 2026-10-14 |
| Competition (`0x91xx`, `0x81xx`): list, entry, register one or three clubs, squad, qualifying match, results, ranking, league end | n/a | OBSERVED | `docs/pes6-competition.md` |
| Competition in-match reports (`0x8140`, `0x814a`, `0x8150`-`0x8158`; PES5 `0x8140`-`0x8158`), checked, tallied when agreed, shown on the web with disputes marked | BUILT | BUILT | READ from both clients; `compe_reports.rs`; the client reads only a u32 status |
| Admin panel, public stats, XML/pipe stats, standings, champions, match edit and delete, soft delete, signup approval, mail digests | BUILT | BUILT | G-ADM-*; panel-side only, effect in game seen on PES6 |

Missing, and why none can be built from facts already read:

1. Closed 2026-10-22: `0x8140`, `0x814a`, `0x8150`-`0x8158` (and PES5's
   `0x8142`) are read. They are the end-of-match result, the enter-match
   request, and the goal, assist, summary and booking reports. The client
   reads only a u32 status back, so they carry no schedule, standings or
   playoff content. `compe_reports.rs` parses all layouts and answers 0 or -1;
   see `docs/pes6-competition.md` "The in-match reports". The World checks
   them and tallies the agreed matches (disputed and rejected records are kept,
   not counted). A retail run is still needed to see them sent.
2. Competition playoff notices, the ranking's "Info as of" time, the Master
   League team path (`+0x194` zero), and scheduling a competition from the
   panel. Read 2026-10-22 (`docs/pes6-competition.md`, the notes before
   "What is open"): PES6 has no playoff message; nothing sets the zone word
   `0x3a8bb58`, so the header is the page's date line as sent; the Master League
   team path is `0x8110` and cup 605 offers it (built, not driven). Scheduling
   from the panel stays open: the cups are fixed and always open, and the panel
   form lives in `pes-service-gate`, not touched in this pass.
3. `0x4387`, `0x6110`, `0x436a`, `0x308c`, `0x60c2`, `0x60f0`: read on
   2026-10-22 ("Closing the client-side gaps" below). `0x436a` (PES5 state
   report), `0x60c2` and `0x60f0` are built; the other three need no World
   effect because the client does not read their answers.
4. Ids the client routes that no server in the audit sends (`0x4327`,
   `0x4341`/`0x4342`, `0x4363`, `0x4375`, `0x450a`, `0x60c3`/`0x60c4`,
   `0x437d`, the `0x9xxx` pushes): read on 2026-10-22. `0x4375` and `0x450a`
   were already sent; `0x437e` (a room setup that lost a player) is now sent.
   `0x4341`/`0x4342` mean "no longer in the room" and have no event to hang
   on; the rest have no consumer or are the Competition agent's.
5. "Remaining" items 1-5 below: answered from the client on 2026-10-22,
   except the menu port's lobby, which is only partly read.
6. Out of scope by decision: a web ladder fed by manual result reports, web
   leagues and tournaments (the cups cover tournaments in game).

## Closing the client-side gaps, 2026-10-22

READ from the PES6 dump (`pes6-dump.bin`, Ghidra project `ghidra-pes6`) and
from `pes5.exe` with objdump. No client was run. Addresses are PES6's unless
a line says PES5. The client's reply router is `0xa56000`: it stores, per
reply id, a flag and a u32 status in tables at `0x3a8b368` and `0x3a8bb68`
(the flag for op N is `0x3a8b368 + 4 * N`), and an id it has no case for sets
the unknown-id status (`-150`) and does nothing else. A request waits on its
reply by polling that flag (`0xa50860`), so a reply the router has no case for
is never waited on.

### The one-byte and empty requests

| Id | Sender | What it is | What the reply does | Server |
|-|-|-|-|-|
| `0x4387` / `0x6110` | `0xb6dee0` / `0xb6e010`, both from `0xa63980(slot, byte, flag)` | The match-over report. `flag` 0 sends this, `flag` 1 sends the lag-out (`0x437b` / `0x60c0`). The one caller (wrapper `0xa64430`, from `0xa5a322`) is step `0xc` of the match step machine, entered from step 7 (`0xa5a27e`) once `0x5d1330` says either side's end query is 1. The byte is `0x3beaf7c`, set there to `0x3be0e69 == 0`: 1 when this client plays the home side | `0x4388` / `0x6111` parse one u32, but the router has no case for them, so nothing reads the status | Default status is the whole answer. The match is recorded from `0x4377` state 10 and `0x4383`, which the same clients also send |
| `0x308c` | `0xb6fe80`, via `0xa7f880` (op `0x16`), from the screen `0xaee080` | A two-way option chosen on a settings screen, confirmed by a dialog (message `0x6c000e` or `0x6c000f` by the value) when it differs from the stored one. The value lives in the client's selected-profile block at `+0x505` and is reset by the client (`0xa94a6d`) | `0x308d` sets op `0x12`; the sender polls it for 7200 frames and treats a non-zero status as failure | Default status 0. There is nothing to store: the client never asks for the value back |
| `0x436a` (PES5) | `0x83cd00`, via `0x496990`, from the step machine at `0x49bdd6` | The match state report: sent when the state last sent (`0x3b7cc7c`) differs from the current (`0x3b7cc7d`), the shape of PES6's `0x4377` | `0x436b`, one u32 | **Built.** `ReportMatchState` with the match in play and no state ending it; state 0 is taken without effect |
| `0x60c2` | `0xb6fd90`, from `0xa64fe0` | The player who stayed in a quick match setup leaving it after the server's `0x60c0` | `0x60c3` has no router case | **Built.** `QuickMatchReport::SetupLeft` abandons a setup that still exists and opens no match |
| `0x60f0` | `0xb6fc60`, from `0xa616e0` | The quick match's room exit (`0x432a` in a room) | `0x60f1` has no router case | **Built.** `QuickMatchReport::Exit` releases the seat, tells the other player and charges a walkout after kickoff, as a closed connection does |

PES 2009's table calls `0x4387`/`0x6110` a boolean from a script-called
native; the PES6 caller above says what the boolean is.

### Ids the client routes that no server in the audit sends

- `0x437e` (PES6). Reaches the handler a server `0x60c0` reaches (`0xa5883d`),
  which in a room on the setup screens (`0x3be6e00` one of `0x1c` to `0x20`,
  `0x24`, `0x25`, or `0x26`/`0x27` at step 8 or 9) sends the lag-out `0x437b`
  (`0xa63ac0`) and leaves the setup. **Built:** a room whose setup loses a
  participant before kickoff sends it to the participants still in the room
  (`Message::RoomSetupAbandoned`). PES5 gets its `0x4375` for the same event
  (inferred; the mid-match use was observed).
- `0x4375` (PES5). Header only; the room screens leave the match screen.
  Already sent as `MatchAbandonedByDrop` (OBSERVED).
- `0x4327` (PES5). The challenger-dropped notice; already sent. PES6 routes it
  too (op `0x29`) but nothing waits on that op and PES6 has no challenge flow.
- `0x450a`. Another way an add-friend offer ends on the asker's screen; sent
  for every refused `0x4504` (OBSERVED, "As the opponent cannot respond, the
  action was cancelled."). The old missing list was stale on this one.
- `0x4341` and `0x4342` (PES6; PES5 routes the same). The router clears the
  client's room block (`0x1f0` bytes at `0x3beac6c`) as the room-exit reply
  `0x432b` does; `0x4341` also redraws the room lists. They mean "you are no
  longer in the room". **Not sent:** the only World event that removes a
  player from a room against their will is the key-value owner kick, which
  broadcasts to the owner too, and a PES6 owner would lose its own room.
- `0x4363` (PES5). Header only; moves the room screen to its state 5
  (`0x485530(5)`, handler `0x487bba`, whose sub-steps call `0x49d170`,
  `0x49d310` and `0x490f30`). Which server event it answers was not read.
- `0x60c3`. No router case; never needed.
- `0x60c4` and `0x437d` (PES6). The router only sets the refresh flags
  `0x3be9218`-`0x3be921d` (`0xa68110`) and stores the status. The lobby
  records that already go out set the same flags, so they add nothing.
- `0x9341` and `0x9342`. A u32 status and a 15-character string with a u16.
  READ 2026-10-22: no sender of `0x9340` exists in either client. PES6: no
  code immediate `0x9340` anywhere in the dump (the id is pushed as an
  immediate by every other sender, e.g. `0x9330` at `0xb78288`), and the
  parsers `0xb78370` (`0x9341`, one u32) and `0xb783c0` (`0x9342`, 15 bytes and
  a u16 into `net+0x153a6`, `net+0x154a2`) are reached only from the router
  `0xb66b00`. PES5: the bytes `40 93 00 00` occur only inside a call
  displacement (`0x4fc36b`) and in a jump table and Shift-JIS text. The router
  copies the pair to `0x3beafb8` to `0x3beafcb`, next to the competition id
  and phase words, and those cells have no reader (one literal reference each,
  the writer at `0xa59098`/`0xa590c8`), so the replies are dead code in the
  shipped client. INFERRED: a request that was removed from the build. Not
  sent, and no trigger can exist.

### Still unread (as of 2026-10-22)

Which screen sends `0x4341`/`0x4342`'s request, what PES5's room state 5 is,
the request sequence on the kind 8 (menu) connection, and the kind 4
service. Each needs a trace of the running client. Later sections read part of
this (the kind 8 and kind 4 server list entries are under "Remaining"); no
later section settles the rest.

## Fixed

| Gap | Titles | Evidence |
|-|-|-|
| `0x436b` rebuilt from parsed sides, losing the team-leader byte and `ff` of empty slots; team selection froze | PES6 | observed: two real clients |
| No `0x4361` to the match starter; its screen stayed blank | PES6 | observed |
| No `0x4330` to the room when somebody joins | PES6, PES 2009 | read from the client's `0x4330` parser |
| `0x4377` states 2-9 ended a match; state 10 recorded nothing; no `0x4378` | PES6 | observed: a full match left no result |
| `0x4377` state 0 ended a match; a return to the menu before kickoff recorded 0-0 | PES6 | inferred |
| No success reply on `0x4386`, `0x434e`, `0x4111`, `0x4381`, `0x4352` | PES5, PES6 | inferred |
| `0x4349` changed nothing; `0x434a` went to the whole room; no `0x434c` | PES6 | inferred |
| The login token was stored as the plain MD5 of key, username and password; the client sends the Blowfish ciphertext of MD5(key, password) | PES5, PES6 | observed: a real login decrypted |
| Players left in a room got no room record or participation when somebody left | PES6 | inferred |
| Taking part carried over into the next room | PES6 | inferred |
| Participant slots in join order, not opt-in order | PES6 | inferred |
| Sides from `0x4369` ignored: captains were the first two to join | PES6 | inferred |
| A non-captain's `0x4373` refused; the answer is always 0 | PES6 | inferred |
| Unknown chat channels became lobby chat; no team or group channel | PES6 | inferred |
| Stored settings lacked the closing `0x3089` and were lost between connections | PES5, PES6 | inferred |
| Profile lists and select-by-slot used list position, and storage renumbered slots | PES5, PES6 | inferred |
| `0x4b00` answered only for room mates | PES5, PES6 | inferred |
| `0x4362` named every occupant, not only participants | PES6 | the captured match |
| PES5 could not play or record a match: readies never started one, and `0x3087` was ignored | PES5 | inferred |
| Play-again left the room without a match id; `0x436f` 0 on the result screen kept participation | PES6 | inferred |
| `0x4345` did not re-send the requester's `0x4330` to the others | PES6 | inferred |
| `0x4321` lacked the fifth byte; on join the room record went out after `0x4222` | PES6 | inferred, and the capture |
| Match progress and settings reached only the room, so lobby room lists went stale | PES5, PES6 | inferred |
| A second `0x4202` was refused | PES6 | inferred |
| No `ffffff11`, no roster hash check (`ffffff12`), no address bans, no user cap | PES5, PES6 | inferred |
| `0x2003` had no live user count and a fixed name | PES5, PES6 | inferred |
| Points were 3 per win and never fell; no play time, rank or recent teams; comment and favourites not stored | PES5, PES6 | inferred |
| No lobby chat history after joining | PES6 | inferred |
| PES5 decline, `0x4325`, `0x4360` and `0x4110` differed | PES5 | inferred |
| 2v2 kit and formation screens waited for every participant | PES6 | inferred |
| Captains taken from slots 0 and 1: a 2 vs 2 leader elsewhere had its team pick refused and setup stopped at team selection | PES6 | read from the client (`0xb71be0`, `0xa60be0`, `0xa64180`) |
| `0x437b` lag-out, `0x3080` friends, `0x2200` ranking pages, no-stats and division lobbies, online users on the admin page | PES6 | inferred |
| Refusal codes for a missing or full room, an unknown profile and a missing detail | PES6 | inferred |
| Banned words, hidden stats, disconnect scoring | PES5, PES6 | inferred |
| The joiner was listed in its own `0x4330` run | PES6 | inferred |
| A goal or clock report outside a match got no answer; a room whose setup lost a player stayed stuck | PES6 | inferred |
| Watching could not be turned off; `0x4b00` was not mirrored to its target | PES6 | inferred |
| Lobby records had no group id, name or role, and a group change showed the lobby nothing | PES6 | inferred |

## Fixed from a real client, 2026-09-30

None of these four could have come from inferred behaviour: the first was
unknown, and the other three are specific to what a live
client does past the point tolerance stops being evidence. All four are read from `capture/86-pes6.jsonl`
(not kept in this repository), two real PES6 clients.

| Gap | Evidence |
|-|-|
| Quick match paired two clients and neither ever joined the room `0x6031` named: no client packet followed at all (NOT fixed; see below) | observed (capture timing: `0x6020`.."0x6031" then nothing on either connection until the next keepalive) |
| Adding a friend who is already on the list hung the requester's "Awaiting opponent's reply" dialog past a minute, even after the other player left | observed (`0x4504` -> `0x4505` `ffffffff`, t=6441578ms, nothing further; contrast the session's earlier accepted request, `0x4505` `00000000` then eventually `0x4506`) |
| The ranking and group pages answered "An error has occurred" even after the URL list carried a port-less address | observed live (a client run against the fixed URL list) |
| Match history was empty: `0x3070` answered an unconditional empty run | inferred: that emptiness comes from overriding a handler PES6 shares with PES5, not from a different wire format, so PES5's `0x3072` layout is the only one anything establishes for this row |

### Quick match: why pairing alone was never enough

`World::take_quick_match_seat` reserved both players a seat and waited for
[`Command::AcceptQuickMatch`](../crates/pes-world/src/command.rs) to actually
seat them - the design comment on that command already said the client "joins
[the room] through the ordinary join path" once told the id. That command
reaches the World from PES 2013's own wire message
(`MSG_QUICK_ACCEPT_MATCH_OFFER_NTL`) and PES 2021's
(`CMD_SEND_MATCHING_RESULT`); PES6 has neither, so nothing ever called it, and
`take_quick_match_seat` never broadcast `Message::RoomUpdated` for the new
room either, so it never reached the room list a client would otherwise
resolve `0x6031`'s id against. The capture is consistent with a client that
looks the id up locally and, finding nothing, gives up silently: this is
inferred from the client's total silence after `0x6031`, not read from the
client's own code, because reading PES6's code was out of reach this session
(the executable on disk is packed - `.text` entropy 6.3 with garbled section
names and an entry point that calls into an unpacking stub at a fixed offset
- and unpacking it needs a dump of the running process, which this session was
not permitted to take).

**Not fixed.** Seating both players immediately, through the ordinary join
path, was tried and checked against the same two clients: they ignore the
unsolicited join and go back to the Quick Match menu, and the server is left
holding a player in a room its client never entered, shown to the lobby as
"Match Room" (observed, 2026-09-30). It was reverted: a fixed-binary pairing
only reserves again. Neither guess (the room missing from the list, a missing
accept) is established. What the client does with `0x6031`'s id has to be read
from its code, which needs a dump of the running process
(a local client-run script), since the executable on disk is packed.

### The friend-request hang

A captured PES6 session shows a successful add-friend end on two packets to
the asker: `FriendRequestSent` (`0x4505`, status 0) and later
`FriendRequestAccepted` (`0x4506`). Asking to add somebody already a friend
instead fell into `Command::AddFriend`'s generic refusal path,
`Reject::AlreadyFriends`, which has no PES6-specific error code
(`error_code` falls to its `-1` default) and renders as `0x4505` `ffffffff`
with nothing to follow. The client's own "Awaiting opponent's reply" dialog
evidently waits for `0x4506`, or for the target to leave, not for a
particular value on `0x4505`, since it did not clear either after the target
left the room later in the same capture. Fixed: `World::on_add_friend`
answers `AlreadyFriends` with `FriendRequestSent` then
`FriendRequestAccepted`, the same two packets an accepted request ends on,
since the two are already friends and there is nothing left to wait for. See
`crates/pes-world/tests/friends.rs::adding_an_existing_friend_answers_as_though_it_were_just_accepted`.

### Ranking pages: one plausible cause removed, the client's own format still unknown

Resolved below: "The ranking pages: the client's own request format, read from
its code" (2026-09-30) and "What decides the "yet to be determined" dialog" in
`docs/pes6-competition.md`. The text that follows is the state at the time.

The `0x2202` URL list changed to port-less URLs in the 2026-09-29 pass;
running a real client against them still produced "An error has occurred",
once after the client connected to the web port and once without connecting
at all. The second is a reachability question this session could not chase
(no docker or proxy access). For the first: the ranking route
(`crates/pes-server/src/rank_pages.rs`, served from `crates/pes-server/src/web.rs`)
ran through the same session/cookie lookup as every other page on the panel,
so an anonymous, machine-generated request from the game's in-game browser
got a `Set-Cookie` header back that it has no jar to keep and no use for.
Fixed: the route now answers before the session lookup runs, with no cookie
on the response (`crates/pes-server/src/web.rs`, tests
`a_ranking_page_sets_no_session_cookie`, `an_unknown_ranking_page_is_a_plain_404`).

**Open, and the more likely cause**: whether an unexpected header is what a
2006-era client's own minimal HTTP client trips on is not established. The
question the task actually asked - what data format the client's browser
parses, and which of the seven page types each menu actually opens - is
unanswered: `dat/e_text.afs`'s strings are compressed per-entry, this
session had no working AFS unpacker for it, and the packed executable (see
above) rules out reading the parser statically. The next session that can
launch the game should read the client's own HTTP fetch and parse code with
`tools/rtti-pe32.py`/`tools/ghidra/`, from a dump.

### Match history: PES6 shares PES5's row layout because it shares PES5's handler

`crates/pes-era-fixedbinary/src/login.rs` used to answer `0x3070` from a
fixed, unconditional empty `0x3071`/`0x3073` run, with a comment reasoning
that PES6 never receives a history at all, so parity meant
sending none. That drew the wrong conclusion: the PES6 handler table in
question is built by
*overriding* specific rows of the table PES5 uses, and `0x3070` is one of the
rows it overrides into "answer nothing" rather than one it replaces with a
PES6-specific format. Nothing establishes any other layout for this row, so
PES5's real handler - a 46-byte record per match, oldest first, documented in
`crates/pes-era-fixedbinary/src/pes5.rs::match_results_body` - is the only
evidence of what `0x3072` looks like at all. Fixed: `0x3070` now reaches
`Command::GetPlayerRecord` the same way it does for PES5, and
`Message::PlayerRecord` renders on the same layout. PES 2009 inherits this
through `Pes2009Profile`'s fallback to the shared handler, the same way it
already inherits everything else this dialect does not override. See
`crates/pes-era-fixedbinary/tests/reference_facts.rs::both_dialects_ask_the_world_for_match_history`.

**Open**: unverified against a real client relaunch, for the reason given
above (packed executable, no permitted dump).

## Read from a running PES6 client, 2026-09-30

A dump of the running client's own memory (`tools/dnshook`'s `dump_image`,
Shollym 2013 patch) let this session finally read the code the two sections
above could only guess at. The pipeline in `docs/reverse-engineering-method.md`
and `tools/ghidra/README.md` worked as written once two gaps in it were
closed, both now fixed in `tools/ghidra/` rather than left as one-off hacks:

- `seed-functions.py` found `.text` by name, and this dump's own section table
  survives unpacking with its section names overwritten by the packer (nine
  sections, all garbage names, real addresses and order). It now falls back to
  the section containing the PE entry point, which is `.text` by construction
  whatever it is named.
- `SeedAndDecompile.java` hard-coded PES 2013's `.text` extent and did not
  skip `#`-comment lines, both fine for a script used on one title. A
  different title's extent now goes in `SEED_TEXT_LO`/`SEED_TEXT_HI`
  (`import.sh` passes them through) instead of a forked copy of the file.

`tools/ghidra/FindScalar.java` is new: it finds every instruction whose
decoded scalar operand equals a wanted value, using Ghidra's own instruction
model rather than a raw byte scan. A byte scan for a command id as a
little-endian constant matches the middle of unrelated instructions and data
tables as often as it matches a real comparison - decompiling those hits
produced obviously wrong C before this existed. It needs a project Ghidra has
run full analysis on (`FastAnalysis.java` as a `-preScript`, about five
minutes on this 7.8 MB `.text`), not the `-noanalysis` seeded project
`decompile.sh` otherwise uses.

### The ranking pages: the client's own request format, read from its code

`FUN_00ace830`/`0xace830` and five siblings (`0xace870`, `0xace8b0`,
`0xace8e0`, `0xace920`, `0xace950`, `0xace980`) each build one page's POST
body through a shared `sprintf`-into-buffer helper (`0xace7d0`), confirming
the four format strings this task already had and the other three:

| Page (client's own order, `0xaab690`) | Body |
|-|-|
| `getrank` | `type=%d&division=%d&from=%d&records=%d&pid=%d&flag=%d` |
| `RankingCup` | `evid=%d&limit=%d&offset=%d&pid=%d&flag=%d` |
| `RankingWeek` | `type=%d&division=%d&weekid=%d` |
| `getgrprank` | `type=%d&from=%d&records=%d&gid=%d&flag=%d` |
| `GrpRankingWeek` | `type=%d&weekid=%d` |
| `getgrpboard` | `pid=%d&from=%d&records=%d` |
| `getgrpinvitelist` | `from=%d&records=%d` |

The dispatcher (`0xaab690`, called from `0xaab710`) picks a builder by a
0-6 "kind" index in the order above, then `FUN_00ace5a0`/`0xace5a0` looks the
URL up by a *different* index from a table at `0xbb4de8` - `[0, 4, 1, 2, 3, 5,
6]` - into the same seven-URL array this server already publishes on `0x2202`
(`pes_service_gate::binary::RANKING_PAGES`), confirming its order needs no
change: kind 0 (`getrank`'s own body) reaches URL slot 0 (`getrank.html`),
kind 1 (`RankingCup`'s body) reaches slot 4 (`RankingCup.html`), and so on
through the table - every kind reaches the URL its own name says, once the
indirection is followed.

`FUN_00ace5a0` also settled what this project had been assuming without
checking: PES6 does not hand this request to a system HTTP stack or render
the reply as a page a person reads. It opens its own raw socket
(`FUN_00b49654`, `FUN_00b49636`/`gethostbyname`-shaped calls, `FUN_00b4964e`
setting `FIONBIO`), writes the request text itself, and reads the reply
itself through the same object. `crates/pes-server/src/rank_pages.rs`'s old
doc comment - "Plain HTML with no script or style sheet, since the game's
browser is old" - was never checked against the client and is likely wrong
for exactly this reason: there is no browser here to render HTML into
anything, only whatever this minimal client-side HTTP layer expects on the
wire. That expected shape - the actual bytes a success or an error reply
carries - was not reached this session; tracing it starts from
`FUN_00ace5a0`'s caller and the state machine driven by the byte at
`_DAT_03b2c460`, which was out of remaining time.

**Fixed, request side only**: `crates/pes-server/src/rank_pages.rs` now
parses the client's own field names (`from`, `records`, `division`) out of
the POST body (`crates/pes-server/src/web.rs` already had `form_fields` for
exactly this shape) and pages and filters the storage-backed tables by them,
instead of ignoring the body and always returning the first 100 rows. The
reply is still HTML, unverified against a client relaunch, and until the
actual reply format above is read this cannot be called fixed for the
"An error has occurred" symptom - only for ignoring fields the client
does send.

### Match history: PES6's own `0x3072` row, not PES5's

The PES5 layout `docs/pes5-pes6-parity.md` used to note as PES6's only
evidence turns out to be wrong at the most basic level: length. PES6's real
`0x3072` parser is `FUN_00b76fd0`/`0xb76fd0`, reached from `0x3072`'s own
command-id check at the same address, and it decodes a *batch* of up to
twenty records out of one packet (stopping early when the packet's bytes run
out, and carrying the count across packets in an in/out parameter - so
sending one record per packet, as this server already does, still decodes
correctly). Each record is 341 bytes, not PES5's 46, built from four typed
field readers whose own bodies were decompiled to get their exact widths
(`0xb79690`/`0xb79600` read a big-endian `u32`, `0xb795c0` a big-endian
`u16`, `0xb79550` a `u8`, `0xb79730` a fixed-width byte copy that
NUL-terminates - called with `0x30` = 48, PES6's own name width
(`PROFILE_NAME_LEN`), never PES5's 16). The field sequence: a `u32`, four
more `u32`s, four 48-byte names, four `u8`s, two `u16`s, ten `u8`s, one more
`u8`, two `u32`s, two more 48-byte names, four `u8`s, two `u8`s. See
`pes6_match_result_rows`'s doc comment in
`crates/pes-era-fixedbinary/src/lib.rs` for the full field-by-field mapping
and address list.

Four names and up to four profile-id slots is consistent with PES6's 2-a-side
co-op: this project's own `MatchRecord` already models the extra
participants (`extras: Vec<(ProfileId, Side)>`) but carries no name for them
and no team name text, only a numeric team id, so those slots and the two
48-byte team-name fields go out zeroed - a real gap, not a guess, and left as
zero rather than invented. The two `u8` occupancy bytes this session does set
(1 for the two known slots, 0 for the two it cannot fill) are the one content
choice made on a hypothesis rather than a client fact: a real client showed
"COM" - its usual placeholder for an empty seat - on the row's right-hand
name, and sending a 46-byte PES5 record to a parser that reads 341 is
consistent with that without needing the occupancy byte to be the cause.
**Fixed, scoped to `Title::Pes6` only**: `Message::PlayerRecord`'s renderer
now calls `pes6_match_result_rows` for PES6 and keeps `pes5::match_result_rows`
for every other fixed-binary title, since PES6's client image is the only
evidence read this session. See
`crates/pes-era-fixedbinary/tests/reference_facts.rs::the_pes6_match_history_is_the_client_s_own_341_byte_record`.

**Open**: unverified against a real client relaunch; the ten unlabelled bytes
and the two co-op name/team-name gaps need either a storage change (to carry
partner names and team name text) or reading what a real client does with a
zeroed value there, whichever comes first.

### Quick match after `0x6031`: the wire parser found, the business logic not

`0x6022` (`QUICK_GAME_FOUND`) and `0x6031` (`QUICK_GAME_RESULT`) each have a
tiny wire-level function that checks the incoming command id and then tail-
calls into a generic per-command dispatcher (`0xb6e9f0` for `0x6022`,
`0xb6ea90` for `0x6031`, both ending in the same two-call sequence,
`FUN_00b79290` then a tail call to `FUN_00b79600`, that every other command's
equivalent wrapper also ends in). That generic dispatcher is what actually
reaches whatever PES6 does with a found pairing or a room id - a per-command
callback this session did not trace, because nothing at the wire-parser level
names it; the callback registration would need either following
`FUN_00b79600` itself or a live trace, and a live trace is outside this
session's permitted scope (no game launch). The `SEAM` comment in
`crates/pes-world/src/world.rs::take_quick_match_seat` is accurate as written
and unchanged: seating both players immediately was tried against two real
clients and is wrong, and nothing this session read establishes what the
client expects instead.

## PES6 follow-up, 2026-10-01: three open items read from the client

All addresses are in the same PES6 dump as above.

**Match history "COM".** The only code touching the client's copy of the rows
is the accessor set `0xadfc80`-`0xadff70` (reached through `*(ctx+0x4cac)`).
Each accessor walks the four slots and keeps those with a nonzero id whose flag
byte (the first run of four `u8` after the names) has bit 1 equal to the side
asked for; the row builder `0xabfa70` asks for side 0 then side 1. The slot
never placed a name. The earlier sends set that byte to 1 for both players, so
both were on side 0 and the right column was empty, drawn as "COM" (inferred:
the only data condition consistent with the observation). Fixed: the byte is 0
for the recording player and 2 for the opponent. Also read: scores are
`goals[0] + goals[1]` per side; the `u16` pair is each side's team id; the
per-side `u32`+name(48) pair is a group id and name; a nonzero byte after the
ten goal bytes at record offset 5 marks penalties. Still zeroed: the third
per-slot byte (client default 5; the "3C" badge was drawn with 0), group
fields, co-op partners. Unverified against a relaunch.

**Ranking and group pages.** The client parses delimited text, not HTML
(`0xace5a0` send, `0xacd250` headers, `0xacd730` records, per-page parsers
`0xacda60`, `0xacdc40`, `0xacde20`, `0xace080`, `0xace230`, `0xace440`,
`0xace570`). Status must be 200, empty lines are skipped, headers then exactly
`count` comma-separated record lines, each range-checked. This explains both
symptoms: the player ranking reads ten header lines and fails on HTML; the
board reads one integer, which HTML parses as zero rows. `rank_pages.rs` now
emits that format and its tests re-implement the client's checks. Field
meanings on screen are chosen except where a check fixes them (played = wins +
draws + losses, points 0 to 1000, division under 5). The reply buffer is
45056 bytes, so pages are capped at 40000 body bytes. Unverified live.

**Quick match after `0x6031`.** The state machine is `0xa84420`: after `0x6022`
the client sends `0x6030` (`0xb6ea40`) and waits for `0x6031`. The `0x6031`
parser `0xb6ea90` opens with a result word; nonzero (the room id this server
used to send) ends the search and returns to the menu, which is the
observed symptom. With zero it reads a 502-byte opponent record (id, names,
two address/port pairs, own port, seat byte) and goes on to build a match
(`0xa7f020`) and start it peer to peer; there is no room join. Implemented in
`quick_match_result_body`. Seat byte meaning (nonzero puts the client in the
first match slot) is read from `0xa7f020`; the two players get opposite values.
Unverified live; open: whether the clients then connect, and how the World
learns the result of a match that never had a room (the reservation room stays
a SEAM).

Single live measurement that would settle the last point: break at `0xa84420`
state 0xb entry (`0xa84983` path) and print `*(int*)(0x3a8d048+0x4928)` and the
seat byte at `ctx+0x154d1`.

## PES6 quick match in-match reports, 2026-10-01

Observed live (two retail clients against the build before this change): a
quick match paired, played to full time peer to peer (1-0) and reached the
result screen, which showed Rating 0 and Points 0 for both. The server
answered every in-match packet with a bare status and recorded nothing.

**What each packet is, read from the client** (same PES6 dump; addresses are
virtual addresses). The client holds two parallel sets of senders and picks
between them with a mode number (`0xa521b0() == 5` is the quick match path,
e.g. `0xa55a00`, `0xa61980`, `0xa63860`). Each quick match sender writes the
same body as the room match sender it sits beside, with a different id:

| Quick match | Room match | Sender | Body | Observed reply |
|-|-|-|-|-|
| `0x6040` | `0x4350` | `0xb6fa10` | u32, u32, 64 bytes (settings record) | `0x6041` status 0 |
| `0x6060` | `0x4373` | `0xb6f030` | u16 team, u16 (`ffff`) | `0x6061` status 0 |
| `0x6070` | `0x436f` | `0xb6f830` | u8 ready state (0 to 4) | `0x6071` status 0 |
| `0x6080` | `0x4377` | `0xb6f780` | u8 match state | `0x6081` (not observed) |
| `0x6090` | `0x4375` | `0xb6f0f0` | u8 side of a goal | `0x6091` status 0 |
| `0x60a0` | not read | `0xb6f1a0` | 2 x (u32, 4 x u8) | `0x60a1` (not observed) |
| `0x60b0` | not read | `0xb6f490` | 16 x u8 | `0x60b1` (not observed) |
| `0x60c0` | `0x437b` | `0xb6fcb0` | none (lag out / link lost) | `0x60c1` status 0 |
| `0x60d0` | `0x4383` (inferred from its reply) | `0xb6dc80` | none | `0x60d1`: the `0x4384` points table |
| `0x60f0` | `0x432a` | `0xb6fc60` | none | `0x60f1` |

The reply dispatcher is `0xb655b0`. `0x60d1` is parsed by `0xb6dd00` in this
order: a status word (filled only when zero), four entries of u32 id, u16,
u32, four u16, u16, u16 (22 bytes), then two of u32, u16, u32 (10 bytes). That
is the layout `match_points_body` already writes for `0x4384`, so the two
tables were one structure all along, and confirms the field order that was
until now inferred. The earlier bare `0x60d1`
status left the whole table zero, which is the Rating 0 / Points 0 observed.
Server pushes the client also parses and this server never sends:
`0x6072`/`0x6073` (ready broadcasts), `0x60a2`, `0x60b2` (settings relays),
`0x60c3`, `0x60c4` (a status word each; read, meaning not established) and
`0x6111`.

Read 2026-10-05 and built: `0x60a0` (sender `0xb6f1a0`) is two entries of a
u32 profile id and four u8; `0x60a2`'s parser (`0xb6f2c0`) reads a u8 (kept
at `+0x8eb`) and the same two entries, applied to the participant whose id
matches, so it is the room's sides relay pattern (`0x436b`, a zero byte and
the request). `0x60b0` (`0xb6f490`) is sixteen u8 and `0x60b2`'s parser
(`0xb6f640`) reads the same sixteen in the sender's order. `0x6072`'s parser
(`0xb6f8e0`) reads a u32 profile id and a u8 and writes the byte into that
participant's ready slot (`+0x8ec`), the body of the room's `0x4371`. The
server now relays each to the other player (`Command::RelayQuickMatch`, the
ready byte from `QuickMatchReport::Ready`) and answers `0x60a1`/`0x60b1`
with the u32 status their parsers read. `0x6073`'s parser (`0xb6fbf0`) reads
one u8, sets every participant's ready slot to 6 and the setup state
(`+0x8d6`) to the byte; nothing the client sends maps onto it, so it is not
sent.

**Implemented.** A paired quick match keeps its reservation room as its match
identity. The first report creates the match (home is the first seat, the
same seat `0x6031` tells the client is first); teams, ready and goals attach
to it; kickoff is both players ready after team selection, or a state report
that is a period of play; the first `0x60d0` closes it out as a room's first
return does, records it ranked through the same `conclude` as a room match,
and answers with the points table. The second `0x60d0` gets the same table,
and when both have asked both seats are released and the search room goes.
`Command::ReportQuickMatch`, `Command::EndQuickMatch`,
`crates/pes-world/src/world/quickmatch_ops.rs`.

**Walkout rules.** A connection closing, or a seat released, while the match
is under way goes through the room match's walkout (`walk_out_of_match`,
factored out of `remove_from_room`): the disconnect policy decides, and the
leaver is charged. A drop before kickoff only drops the setup. `0x60c0` is
treated as a room's lag-out, not as an accusation: before kickoff it resets
the setup, during play it marks the reporter, and a match both players
reported is not recorded. The one observation (a client crashed at team
select, the survivor sent `0x60c0`) says the sender is the player who
stayed, so blaming the sender would charge the wrong player.

**Inferred, not settled by the client's code, with the measurement that would
settle each:**

1. *Goal side byte is absolute and only one client reports.* Settled from
   the client (READ, 2026-10-02). The goal handler `0xa64250` takes the side
   as its argument and keeps two counters on every client, `0x3beaf94` and
   `0x3beaf98`; the client whose participant index (`0x3a8d3b8`, set by
   `0xa622c0` from its own profile id's position among the four match slots)
   equals the reporter index `0x3a8d3b4` (set to 0 by the same function)
   counts a byte of 0 into `0x3beaf94` and sends it (`0xa63770` to `0x6090` or
   `0x4375`); every other client counts the same byte of 0 into `0x3beaf98`
   and sends nothing. So the byte names the side of participant slot 0 as 0
   whichever client scored, and only the slot 0 client sends goals. The state
   report (`0xa63860`, `0x6080`/`0x4377`) is behind the same reporter check
   and the same game-mode table (`0xa6441c`, `0xa64348` are identical).
2. *Kickoff is both ready bytes after team selection.* Still inferred. The
   state report is gated exactly as the goal is, so the observed match's goal
   with no state report means the state sender's callers (the function at
   `0xa64380` and `0xa64850`, which sends state 10) were not reached in a
   quick match, not that the reporter check failed. Which calls reach them is
   a live question: break at `0xa63860` in a quick match.
3. *The seat is the side.* Settled for the reporter (READ): the seat byte
   that `0x6031` gives one client puts it in the first match slot
   (`0xa7f020`), which is participant slot 0, the reporter, and the side a
   goal byte of 0 names. This server makes that seat home.
4. *Row order of the points table.* Home then away, as for a room. The client
   finds its own row by id (`0xb6dd00` only stores; the reader was not
   followed), so order should not matter; a relaunch showing the right
   numbers under the right names settles it.
5. *`0x60c3`/`0x60c4`.* Parsed status words, probably the survivor's notice
   that the opponent left. Not sent. A capture of Konami's server's reply to a
   dropped peer is the only source.

Unverified against a relaunch.

## Remaining

Answered from the PES6 client on 2026-10-22; the reading is in "Closing the
client-side gaps" below.

1. **The menu port's lobby.** Partly read. The client picks a kind 8 (menu)
   server from the `0x2003` list by trying the last entry first and walking
   back (`0xa84b61`-`0xa84baf`), so with several kind 8 entries the last one
   is dialled first. Which lobby list that connection asks for was not
   traced, so this server keeps serving the game lobbies there.
2. **Server list entries.** READ: the client buckets the list by kind 0 to 8
   (`0xa56232`-`0xa56292`) and asks for kinds 3 (the game service), 8 (the
   menu) and 4 (a third service tried in list order, `0xa84f99`). Kinds 1
   and 2 are the services it is already connected to. Nothing asks for 0, 5,
   6 or 7 by constant. This server lists the gate, login, game and menu
   kinds the client uses, and nothing else is read.
3. **Lobby traffic during a match.** READ: the router stores lobby records
   (`0x4222`, `0x4303`) and chat (`0x4402`) whatever screen the client is on;
   only the rebuild of its on-screen lists is gated, and `0xa52d80` skips it
   while the online menu scene is not the active one, which a match is. So
   the client tolerates the traffic and shows it when the menus return. Both
   choices are safe; this server keeps sending.
4. **`0x3088` padding.** READ: the parser (`0xb772d0`) reads a u32 length,
   then exactly that many bytes (at most `0x3fc` a chunk and `0x7f8` in
   all, otherwise the chunk is skipped) and ignores the rest of the packet.
   Trailing zero bytes change nothing; this server sends none.
5. **Marker body lengths.** READ: the markers whose table entry has no parser
   (`0x3086`, `0x3089`, `0x3123`, `0x4213`, `0x4301`, `0x4303`, `0x4786`,
   `0x9101`, `0x9103`, `0x9203`, `0x9303`, `0x9323`, `0x9411`, `0x9413`) ignore their body, so its length cannot matter. A marker
   with a parser reads exactly one u32 status (`0xb79600`), so four bytes
   are the minimum and extra bytes are ignored.


## Overall Rankings "yet to be determined", 2026-10-01

Resolved in `docs/pes6-competition.md` ("What decides the "yet to be
determined" dialog") and the second pass below. The text that follows is the
state at the time.

Live result after the first text-format fix (observed): the page parsed, but
showed "Rankings have yet to be determined", "Info as of 0:00 AM" and a player
count of 0. Read from the client: the all-time header's third line is not a
title. Its getters `0xaeb070` and `0xaeb0c0` (script bindings in the table at
`0xad05f0`) run the string through the date reader `0xa94590`/`0xa92a40`, which
reads fixed positions (`YYYY/MM/DD HH:MM:SS`), and return the hour and minute;
text that is not a date gives 0:00. The weekly pages carry two such dates (start
and end, `0xaeb820`, `0xaeb860`). The four-number line is the divisions' point
thresholds (`0xaeb370` compares each record's points, 0 to 1000, against them),
so it is now `250,450,600,750`. Inferred, not read: that the unparseable date is
what selects the "yet to be determined" text (the choice sits in the client's
script data, not in native code I could follow). Unverified live.

Scoping: profile ids are one counter across titles and storage kept no title.
`Event::ProfileTitled` (emitted on profile creation and selection, stored in
`profile_titles`) now records it, and the ranking and group pages list only
profiles tagged `pes6` or `we2007`. Profiles that predate the tag, and
key-value-era profiles (which do not pass through the World's selection),
are left out until a PES6 player next selects them.

## Overall Rankings, second pass, 2026-10-01

Live (observed): with the header and date fixed, the page still showed
"Rankings have yet to be determined" and a player count of 0 although the
reply carried two records (`2/2`). Read from the client:

* The ten header lines are driven by a table at `0xbb4e20`, one parser per
  line. Line 1's parser (`0x970490`) is `xor eax,eax; ret`: its text is never
  read. Line 2 (`0xacd3f0`) is `count/total` split on `/`: the count, clamped
  to 0..100, is how many record lines the client then reads (`0xacd8d0` hands it
  to the record reader `0xacd730`), the total is stored for the screen. A
  leading `<br>` in the first number is skipped. Line 3 is a string under 32
  bytes (the date). Line 4 is the four thresholds. Lines 5 to 9 are five
  `a,b,c` triples stored at `0xacd480`, and line 10 is the own row
  (`0xacd580`: name, points, two divisions, rank).
* The screen's native getters (binding table built at `0xad05f0`) are
  `0xaeb110` (the total), `0xaeb1e0` (records parsed), `0xaeb1a0` (rank of the
  first record minus one), `0xaeb070`/`0xaeb0c0` (hour, minute of the date),
  and `0xaeb010`/`0xaeb160`/`0xaeb150` (the request's division, type and a
  context field). Every one returns its failure value unless the fetch
  status (`ctx+0x170e4`, `0xaabb30`) is zero. None reads the five triples.
* The text "yet to be determined" and the place the count is drawn are not
  in the executable (neither the ASCII nor the UTF-16 string is present, and
  the game directory holds no plain ASCII copy), so the branch that chooses them is
  in the screen's script data. Not read.

Consequence: the date parsing means the fetch and header parse succeeded, so a
count of 0 with the page we sent means the page the client received had no
records. The one place this server made that happen is the request's own
arguments. `division` was compared against the season system's numbering
(from 1, zero for an unplaced player) while the page prints and the client
checks the 0 to 4 points numbering, so any `division` the client sent that was
not zero emptied the page. Changed: a division matches on either numbering and
a filter that matches nobody is dropped; a `from` at or past the end starts at
the first row (chosen; the client's meaning of `from` is not read). The page
request is now logged at info level (`ranking page requested`, with the POST
body) because the actual `type`, `division`, `from`, `records`, `pid` and
`flag` the screen sends have not been observed.

Not settled. Measurements that would settle it, one run:

1. The server log line above gives the request. If `division` or `from` is
   not what the first fix assumes, it says what.
2. Break at `0xace830` and print the request struct at `*(int*)($esp+4)`:
   byte 0 type, byte 1 division, byte 2 flag, dword at +4 from, +8 records,
   +0xc pid.
3. Break at `0xaeb13f` (return of the total getter) and `0xaeb20f` (records
   parsed) and print `eax`; at `0xaabb30`'s return, `eax` is the fetch status.
   If the getters return the expected 2 and the screen still says 0, the text
   is chosen from script data by something else (the triples are the
   remaining unread inputs), and the five triples are what to vary.


## The PES6 client's message table, 2026-10-02

`tools/pes6/message-table.py` reads every packet id the PES6 client builds and
every one it routes out of the dump above, with no Ghidra: senders are the
literal pushed before each call to the header setter `0xb79230`; parsers open
with `cmpl $id,(%reg)` and return `-0x46` on a mismatch; and the ten reply
dispatchers (`0xb655b0`, `0xb659f0`, `0xb663b0`, `0xb668f0`, `0xb669b0`,
`0xb67240`, `0xb67640`, `0xb68270`, `0xb68930`, `0xb690e0`) are run
symbolically for all 65536 ids. READ: 136 ids sent, 275 routed. The table is
`corpus/pes6/reference/message-table.txt`, and
`crates/pes-era-fixedbinary/tests/gap_report.rs` holds this server against it.

First count (before any change on this date): of the 136 requests, 4 go to the
news service, 10 are answered directly, 79 reach the World, 1 is consumed and
42 get only the default `id + 1` status. Every default reply but one lands on
an id the client routes; `0x4700` (mail send) does not. Five ids this server
sends PES6 have no case in the client: `0x3032` (answers a request PES6 never
sends), `0x4505` (the client waits for `0x4506`
or `0x4507` instead), `0x4701`, and `0x4781`/`0x4783`, inbox
list markers, where the client reads `0x4782`, `0x4784` and `0x4786`.

The 0x81xx and 0x9xxx families (25 requests) are built by the login state
machine and the in-match code; their
meaning is not read and they stay on the default reply, which the client
routes.

After this date's changes: 80 reach the World, 41 get the default status (each
named with its reason in `SEAMS`, every one landing on an id the client
routes), and two ids this server sends PES6 have no client case, both
harmless: `0x3032` and `0x4505`.

### Mail, read from the client

The PES6 client has mail. Read from the dump
(`crates/pes-era-fixedbinary/src/mail.rs` has every address):

| Request | Body | Client reads |
|-|-|-|
| `0x4700` send | u32, 512 bytes of text, u32 | `0x4702`: u32 status |
| `0x4780` list | none | `0x4782`: u32 status; `0x4784` per mail; `0x4786`, no body |
| `0x4790` | u32 mail id, u8 | `0x4791`: u32 status |
| `0x47a0` | u32 mail id, u8, u32 | `0x47a1`: u32 status |

A `0x4784` record is 596 bytes: u32 mail id, u32, 48-byte name, 512 bytes of
text, 19-byte date, u32 flags, u8, u32 time. Bit `0x400` of the flags files a
record in the client's second list; the first holds 25 (its records are
`0x670` apart and the second list starts at `+0xa0f4`). The client formats the
date it shows from the last u32 through the C runtime's time conversion, so
that is Unix seconds (inferred). It keeps `byte == 1` as a per-mail flag that
`0x4790` later sets; which state 1 means is not read.

Implemented: `0x4700` is `Command::SendMail` (the first u32 taken as the
recipient's profile id, inferred), `0x4780` is `Command::ListMail` for the
inbox, rendered as above with the newest 25. `0x4790` and `0x47a0` stay on the
default status, which is the one u32 their parsers read. The client also routes
a bodyless `0x4704`; its meaning is not read and nothing sends it, so mail
reaches an online recipient on their next list.

Inferred and chosen, with what would settle each: the recipient field (a live
send, reading `0x4700`'s first u32 against the recipient's id); the u8 (break
at `0xa8b52b` when a mail is opened and read `cl`); the trailing u32 of
`0x4700` (the same send). Unverified against a relaunch.

### A refused friend request ended nowhere

The client has no case for `0x4505` (READ: the message table), so a refusal
of `0x4504` on it, which this server sent, never reaches the asker, whose dialog waits for `0x4506` (accepted) or `0x450a`
(failed), both parsed as one u32 (`0xb6b640`, `0xb6b790`). The 2026-09-30 fix
covered one refusal (already friends) by answering it as an acceptance; every
other refusal (no such player, a full list, oneself) still hung. A refused
`0x4504` now sends `0x450a` with the same code after `0x4505`. That `0x450a`
ends the asker's wait is inferred (it is sent to whoever made the offer);
`0x4505` is kept because the client drops it harmlessly.

## Rankings columns and quick match setup, 2026-10-04

Observed on two retail clients (gate at 0d171e3): Overall Rankings' column
headed Rating showed 150 for both players (their points), Weekly Rankings'
column headed Points showed 513 and 487 (their ratings), and when one player
backed out of quick match team selection the other stayed at "Kit selection
[1/4]", ignoring Back. The gate logged two page requests, both to
`we10getrank.html`: `type=6&division=5&...` then `type=8&division=5&...`.
Addresses below are in the same PES6 dump.

### Which record field each ranking column draws (READ)

The getrank record parser `0xacd900` stores field 3 at `+0x08` (u32),
field 9 at `+0x22`, field 10 at `+0x1e` and field 11 at `+0x20` (u16 each;
9 and 10 checked 0 to 1000, 11 under 5). The cell drawers are a table of
`(cell id, function)` pairs at `0xe85448`: rank (`0x28`, `0xad7790`), name
(`0x23`, `0xad7810`), then two sets of four selected by `0xad7a90` through
`0xe85498`. The first set is `0x24` field 9 (`0xad77d0` via the getter
`0xaeb700`), then wins, draws, losses; the second is `0x24` field 3
(`0xad7900` via `0xaeb4b0`), then played, win ratio (`0xaeb640`) and longest
streak. No getter reads `+0x1e`. With field 3 the rating and field 9 the
points, the observation above means the column headed Rating draws field 9
and the one headed Points field 3. Fixed: field 3 is the points, field 9 the
rating. `0xaeb370` picks the division icon by comparing field 9 against the
header's four thresholds; the icon is drawn when a screen field equals 6
(`0xaea680`). The thresholds stay `250,450,600,750` (chosen), so the icon now
follows the rating against the points thresholds. Open, live: whether that
icon disagrees visibly with the division column.

The weekly page (`0xacdce0`, records of 72 bytes) keeps field 3 at `+0x10`,
drawn under the same cell id by `0xaebb70`; it carries the points too.

### The getrank `type` and `division` arguments

The request is built by `0xaeac50` from a type and a division
(`0xaabb50` starts it). The type comes from the table at `0xe857b0`: eight
rows `(key, a, b)` with `b = a + 8` (`(6,6,14)`, `(2,2,10)`, `(3,3,11)`,
`(4,4,12)`, `(0,0,8)`, `(1,1,9)`, `(7,7,15)`, `(5,5,13)`); `0xad0800` sends
column `a` with an explicit division and `0xad0900` column `b`. The division
goes through `0xe85810`, which maps the screen's index 0 to 5 and 1 to 5 to
4 to 0 (READ). Inferred from the one observed pair: types 8 to 15 are the
weekly band, and division 5 is every division while 0 to 4 are the record's
own numbering, 4 the top. Implemented in `crates/pes-server/src/rank_pages.rs`.

### The player left behind in a quick match setup (READ)

Received ids are handled by the switch at `0xa56000` on `0x3a8d04c`. A
server `0x60c0` (its parser `0xb6fd50` reads no body) and the room match's
`0x437e` both go to `0xa5883d`. Unless `0x8ba2f0()` is above 2
(`0xa63170`, not read further), in quick match mode (`0xa521b0() == 5`) and on one of
the screens `0x3be6e00` = `0x1c`, `0x1f`, `0x20`, `0x24`, `0x25`, or `0x26`
/ `0x27` at step 8 or 9, it calls `0xa64fe0(3)`, which sends `0x60c2`
(`0xb6fd90`) and leaves the setup (`0xa51c40`). On any other screen it
does nothing. Which screen id "Kit selection" is was not read. The leaving
client's own exit is `0xa616e0`, `0x60f0` in a quick match and `0x432a`
(room exit) in a room; the gate logs a default reply once per id, and no
`0x60f0` was logged in the observed run, so that is not what the leaver
sent. Its back-to-menu `0x60d0` and its lost link `0x60c0` both are
handled requests and are not logged, so which one it sent is not known.

Implemented: when a paired player leaves a setup before kickoff (`0x60d0`,
`0x60c0`, or the seat released by a closed connection, a cancel or a new
search), the other seat holder that has not itself gone back to the menu is
sent `0x60c0` once, and the setup is dropped. A seat holder that has asked
`0x60d0` also stops a later report from starting a new match.

`0x6040` has one sender with the room's `0x4350` (`0xa55a00`), and a
received `0x6040` takes the room's `0x4350` path (`0xa58504`, `0xa55f50`).
A room relays `0x4350` to the other occupants, so `0x6040` is now relayed to
the other player with the sender's body and acknowledged with `0x6041`
status 0 (observed before as the default reply, and the setup carried on).

## PES6 on two retail clients, 2026-10-06

Two PES6 clients (Shollym 2013 patch) through
a local client-run script, which relaunches a boot that freezes in the
patch's loader. Addresses are in the
same PES6 dump as above.

Checked as built: the quick match relays (`0x6040` settings, `0x60a2`,
`0x60b2`, `0x6072` ready) reach the other client and both reach Kit
selection; Overall Rankings' Rating column shows 512 / 488 and Weekly
Rankings' Points column 150 / 150; Division Rankings sends `division=0`
and `division=4`, Weekly sends `we10RankingWeek.html` with
`type=0&division=5&weekid=0`; a declined friend offer shows the asker "As
the opponent cannot respond, the action was cancelled." (`0x450a`).

### Mail open, delete and the Outbox (READ, OBSERVED)

`0x4790` and `0x47a0` were answered with a default status and changed
nothing. Read: the inbox screen sends `0x4790` with the u8 1 the first time
a mail is opened (`0xadd330` sets its flag and calls `0xa8b4f0`, which
reads the inbox record and calls the sender `0xb6b170`), so the record's u8
is "opened". `0x47a0` comes from two callers: `0xa8b5e0` reads the inbox
record (count at `+0x141e4`) and sends u8 1, `0xa8b0a0` the second list
(count at `+0x141e8`, 25 records in) and sends 0; its u32 is the record's
second field. So the second list, flag `0x400`, is the Outbox, as on PES5,
and one `0x4780` fills both. Now `0x4790` marks the mail read, `0x47a0`
deletes from the folder its u8 names, both answer the client's one u32
status, and `0x4780` lists received mail then sent mail flagged `0x400`
(`crate::mail::write_received`, `write_sent`). OBSERVED: opening stored
`MailRead`; Delete in the Inbox and in the Outbox left both empty; the
Outbox lists the sent mail "To player1".

### Friend rows (READ, OBSERVED)

`0x4582` was sent as an id and a 48-byte name per row. The parser
`0xb6bbc0` reads i32, u16, u8, 32 bytes, u8, u8, u32, 64 bytes, u8 per row,
fifty kept, and no name: the client keeps names from `0x4524` and merges a
row into its entry by the i32 (`0xa81390`, `0xa7c590`). That tail is the
same as a search hit's after its name (`0xb6bde0`). The u16 is looked up
among the server list's entries by their last field (`0xa510f0`; 0 finds
nothing); this server's main entry carries 3 for PES6, read out of the
running client. The state byte lands at `+0x49` and `0xa93ed0` turns it
into the drawn status: 3 and 8 give 4, 4 gives 5, 5 and 6 give 6, anything
else 0; the lobby name is copied for display only at 3 (`0xa7c60b`). That
is PES5's mapping one higher, so 3 is taken as in a lobby, 4 online
elsewhere and 5 in a match (INFERRED from PES5's labels). OBSERVED: the
Friend List shows "Server Rust, Lobby 1, Room Name Room player1" with "Go
and meet" enabled, where it showed "Offline" before.

### Removing a friend (READ, OBSERVED)

The remover's list kept the friend after "Mutually deletes players": its
`0x4521` parser (`0xb6ba10`) reads one status and nothing else, and the
client drops an entry only on `0x4525` (`0xb6b560`), which went to the
other player only. Both now get it. OBSERVED: the remover's list read "Not
registered." right after.

## The PES5 client's message table, 2026-10-05

The first read of a PES5 client image. `pes5.exe` (Original Season v8 patch)
is not packed, and its `.text`, `.rdata` and `.data` sit in the file at
`VA - 0x400000`, so `tools/pes5/message-table.py` reads the executable itself
with objdump and no Ghidra. The network layer has the same shape as PES6's:

- Header setter `0x846a80` (id at +0, body at +0x24, length at +0x438), the
  same as PES6's `0xb79230`. Encoder `0x847010` writes the 24-byte header (id
  and length big-endian, a sequence number, then a 16-byte digest over header
  and body); send wrapper `0x845d30`.
- Six reply dispatchers, called in a row from `0x8450e0`, one per receive slot
  at `+0x3af8`: `0x841230` (news service, ids `0x2002`-`0x200b`), `0x841360`
  (login service), `0x8417a0`, `0x8427d0`, `0x843950` (lobby services) and
  `0x844b70` (the `0x9xxx` family).

READ: 66 ids sent, 140 routed (committed as
`corpus/pes5/reference/message-table.txt`, ids and addresses only; regenerate
it with `tools/pes5/message-table.py <pes5.exe>`). `crates/pes-era-fixedbinary/tests/gap_report.rs`
holds the PES5 profile against it as it holds PES6: every request answered or
a named seam, no reply on an id the client does not route. Every
row is a literal in the client's code; a recv row says the client routes the
id, not what it does with the body. The server-side lists below are read from
`profile_pes5.rs`, `login.rs` and `lib.rs`, not produced by a test run.

### `id=0x0003` at every login: the client's goodbye, unhandled on the news port

READ: `0x845ea0` builds `0x0003` with an empty body (length 0, the normal
24-byte header), sends it through `0x847010`, and then calls `closesocket`
(import `0xace370`, ws2_32 ordinal 3). It is the client's close routine for a
service connection, called from `0x840bd6`, `0x840c69`, `0x840f15` and
`0x840f71`. So the frame is well formed; it is sent each time the client
leaves the news service for the login service.

The warning comes from this server, not from the frame. The news port is
served by `pes-service-gate`'s `NewsProfile` through `stateless_loop`
(`crates/pes-runtime/src/runtime.rs`), which only stays quiet about an
unclaimed packet when `profile.parse` returns `Command::Disconnected`.
`NewsProfile::parse` returned `Unhandled(Id(packet.id))` for every id, so
`0x0003` fell to the warning, and `request_key` has no command name for a
bare id, hence "could not be read far enough to name". Fixed: `NewsProfile::parse`
now maps `ids::DISCONNECT` to `Command::Disconnected`, as the PES5 and PES6
game-service profiles already did, on every news dialect (PES5 and PES6 alike;
`pes-service-gate/tests/e2e.rs`, `the_clients_goodbye_is_named_on_both_news_dialects`).

### Requests the client sends that this server does not answer usefully

Each falls to the default `id + 1` four-byte status (as read; the friend,
mail and profile-selection items are fixed, see "Friends, mail and profile
selection, fixed from the client's code" below, and the rest are named
seams in `gap_report.rs`):

- `0x4504` friend add (sender `0x83b130`): `0x4505` is not routed by the
  client; it routes `0x4506`/`0x4507`, as PES6 does. The PES6 profile parses
  `0x4504` into `AddFriend`; the PES5 profile does not parse it at all.
- `0x4510` friend remove (`0x83b400`): `0x4511` is not routed; the client
  routes `0x4512` (parser `0x83b460`). PES6 parses it; PES5 does not.
- `0x4700` mail send (`0x83aad0`): `0x4701` is not routed; the client routes
  `0x4702` (parser `0x83ab60`). PES6 parses it through `mail.rs`; PES5 does
  not.
- `0x436a` one byte (`0x83cd00`, called from `0x496a01`): the default
  `0x436b` is routed (parser `0x83cd60`). Meaning not read.
- `0x4508`, `0x450b`, `0x4520`, `0x4522`, `0x4790`, `0x47a0`, `0x4a02`,
  `0x4a10`, `0x8140`-`0x8158`: default status, each landing on an id the
  client routes (`0x4a11`'s parser reads a longer record than four bytes, as
  on PES6).

### Ids this server sends PES5 that the client has no case for

Both fixed (below); `gap_report.rs` now fails on any id this server sends
PES5 that the table does not route.

- `0x3041`: the refusal or acceptance of a profile selection
  (`Operation::SelectProfile` through `crate::reply_packet_for`). The client
  routes only `0x3042` (parser `0x83d9e0`), so a refused selection is
  silence.
- `0x4781`/`0x4783`: the inbox markers (`write_inbox` in `lib.rs`). The client
  routes `0x4782`, `0x4784` and `0x4786` (parsers `0x83ac00`, `0x83ac60`),
  the same ids PES6's `mail.rs` already sends.

Ids the client routes that this server never sends PES5 include `0x4327`,
`0x4341`/`0x4342`, `0x4363`, `0x4375` (parser `0x83d0d0` takes the header
only), `0x450a`, and the 0x81xx/0x9xxx replies.

Read 2026-10-05: `0x450a`'s parser (`0x83b2c0`) reads one u32 into the
status word; the dispatcher (`0x842090`) queues it as event `0x450a`, and the
room screens close the offer dialog on it as on `0x450d` (`0x48674b`: a
dialog code of 2 or 0 by a flag, against `0x11` for `0x450d`), so it is
another way an offer ends on the target's screen. Which end it is (an asker
gone, a list full) is not established, and `0x450d` already closes the
dialog for every end the World knows, so it is not sent. The 0x81xx requests
(`0x8140`, `0x8142`, `0x8150`-`0x8158`) are built by the in-match code
(`0x496aef`-`0x497ecc`) on connection slot 4 of the network state
(`[0xfb7198] + 4 * 0x134`), not the lobby connection; `0x8141`/`0x8143`'s
parsers read one u32 and `0x8151`-`0x8159` have none, so the default status
the server sends satisfies them. `0x8101`-`0x8131` (dispatcher `0x843950`)
and the 0x9xxx family (`0x844b70`) are routed with no request in the
client's table; what they carry was not read past their parsers' field
types (`0x8121` a record with strings, `0x845230`). The friend pushes
`0x4506`/`0x4507`/`0x450d`/`0x4524`/`0x4525` are now sent (below). What was
read of the rest, without a meaning: `0x4327`, `0x4341` and `0x4342` each read
one u32 into the status word (`0x83c140`, `0x83c9c0`, `0x83ca10`) and reach
the game only through the main handler's flag table (`0x498f68`); `0x4363`
(no parser) moves one room handler to its state 5 (`0x4869d0`); `0x4375`
(header only) makes the room handlers call `0x470340(0)`, `0x470370(0)`,
`0x49d310(1)` and `0x4bba90(0)` and clear the sub-state (`0x486b5a`,
`0x487137`), which reads as leaving the match screen. None is mapped to a
World event, because what each is for is not established. (Corrected 2026-10-05: `0x4305`, room closed, parser `0x83c3b0`, is
sent; `profile_pes5.rs` calls `write_room_closed` whenever a room empties.)

### Friends, mail and profile selection, fixed from the client's code

Implemented 2026-10-05, every layout READ from `pes5.exe` (senders, parsers,
and the dispatchers that route the replies). Helper functions: `0x846b20`
writes a u8, `0x846ba0` a u16, `0x846c60`/`0x846be0` a u32/i32, `0x846ce0`
bytes; `0x846da0` reads a u8, `0x846e10` a u16, `0x846e50`/`0x846ee0` a
u32/i32, `0x846f80` a fixed-width string it NUL-terminates.

| Request | Sender, body | Answer |
|-|-|-|
| `0x4504` offer | `0x83b130`, no body | asker: `0x4506` u32 status (`0x83b180`); target: `0x4507`, no body (`0x83b1d0`) |
| `0x4508` respond | `0x83b210`, u8 (1 accepts) | `0x4509` u32 status |
| `0x450b` withdraw | `0x83b310`, no body | `0x450c` u32 status; target: `0x450d` u32 |
| `0x4510` remove | `0x83b400`, u32 profile | `0x4512` u32 profile id (`0x83b460` deletes the matching entry) |
| `0x4520` block, `0x4522` unblock | u32 profile each | `0x4521`, `0x4523` u32 status |
| (push) | | `0x4524` i32 profile, u8 flag, name[16] (`0x83afd0`); `0x4525` i32 profile (`0x83b0b0`) |
| `0x4700` mail | `0x83aad0`, u32, text[512], i32 | `0x4702` u32 status |
| `0x4780` inbox | `0x83abb0`, no body | `0x4782` u32 status, `0x4784` per mail, `0x4786` empty |
| `0x3040` profile select | `0x83d980`, u32 | `0x3042`: u32 status, then the record (`0x83d9e0`) |

What each is taken to mean, and how firmly:

- `0x4504` names nobody, so the World offers friendship to the other occupant
  of the asker's room (`Command::AddRoomOpponentAsFriend`). INFERRED: a PES5
  room holds two, and the sender is called from `0x4947d0` and `0x496740`,
  beside the in-room and in-match senders.
- `0x4506` is the offer's outcome: the room handler at `0x486fe5` goes to its
  accepted state on status 0 and to a failure state otherwise (READ). So an
  acceptance is `0x4506` 0, and a decline, a full list or a refused offer is
  `0x4506` with the code. The client routes no `0x4505`; nothing answers the
  offer itself.
- `0x4507` opens the target's dialog on the id alone (`0x486469`, READ).
- `0x450d` to the target when the asker withdraws: the handler that takes
  `0x4509` (`0x4869c7`) closes the offer on `0x450a` and `0x450d` alike
  (`0x486b88`, READ); which of the two is the withdrawal is INFERRED from the
  numbering (`0x450b`, `0x450c`, `0x450d`). A new `FriendFailure::Withdrawn`
  carries the difference; PES6 and the key-value era render it as before.
- `0x4524`/`0x4525` keep the client's own 70-entry list (`+0x95c8` in its
  network state), one entry at a time: `0x4524` takes the first free slot
  without looking for the id, so a block of a friend removes the friend row
  first. The World sends them beside every `FriendList` push
  (`Message::FriendListEntryAdded`/`Removed`). Flag 1 for a blocked player is
  INFERRED (PES6's list rows use 1); the client counts flag 0 and non-zero
  apart. Whether the original server sent the whole list this way at login
  is not read; nothing here does.
- Mail is PES6's except the name width (16, `push $0x10` at `0x83ad19`) and
  the record count: `0x83ac60` keeps a ring of 50 slots of `0x23c` bytes.
- A refused profile selection is `0x3042` with the code in front of an empty
  398-byte record (the status's value, CHOSEN: the World's error code).

Tests: `crates/pes-era-fixedbinary/tests/pes5_social_wire.rs` (parse from the
client's bodies, through the World, rendered on the wire),
`crates/pes-world/tests/friends.rs`. Not run against a client.

`0x4582` (parser `0x83b6f0`, READ 2026-10-05): rows of i32, u16, u8,
string[32], string[32], u8, u8 (73 bytes; 76 is the client's in-memory
stride), at most 50. The client matches each row to its friend and block
lists by the i32 (`0x4a8a18`), copies the first string to the display when
the first u8 after the strings is 2 and the second string whenever it is not
empty (`0x4a6f90`). This server sends the profile id, the lobby and room
names, and state 2 for an online friend; the u16, u8 and last byte are zero.

### What the client sends at match end

READ, from the senders and their callers:

- `0x4368` goal (`0x83cc50`): one byte. Matches `GOAL_SCORED` in the profile.
- `0x4370` match exit (`0x83cdb0`): two bytes, the two arguments of its
  callers. The caller at `0x49b6b2` passes 1 as the second byte; the callers at
  `0x496b58` and `0x496c56` pass a variable. The profile reads byte 1 == 1 as
  abnormal, which agrees with the one constant caller.
- `0x3087`, `0x3088` twice, `0x3089` (`0x83e330`, called from
  `0x478653`): one three-step upload of a blob of at most 0x500 bytes (the
  caller at `0x479d25` passes 0x500). `0x3087` carries an i32 and a u32 (the
  caller's argument); each `0x3088` carries a u32 and a chunk of up to 0x3fc
  bytes (two chunks for 0x500); `0x3089` is empty. This is the same sequence
  and shape the server sends back as settings (`write_settings`), so it reads
  as the client's settings upload.

The profile treats `0x3087` as `MATCH_RECORD` and concludes the match on it
(`side_effect`, `Command::ConcludeMatch`). The client code says `0x3087` opens
a generic blob upload (INFERRED: that it is the settings blob, from the shared
shape and the 0x500 size). If the client also uploads this blob outside a
match end, a stored result keyed on `0x3087` depends on `ConcludeMatch` being
a no-op with no match in progress. When the client calls `0x478653` is not
read. No packet in the PES5 send table carries a final score; the score is
what the `0x4368` reports add up to.

Fixed: the PES5 profile no longer turns `0x3087` into `ConcludeMatch`; it is
answered from the fixed table as before and its `0x3088` chunks are stored as
settings. The match is recorded by its own reports: the World concludes it
when the last player in it sends `0x4370` (both abnormal still discards it),
with the score from the `0x4368` goals, and a player who disconnects instead
ends it through the disconnect path. `ConcludeMatch` remains a no-op with no
match running (`crates/pes-world/tests/pes5_match.rs`;
`crates/pes-era-fixedbinary/tests/dialects.rs`,
`pes5_0x3087_starts_a_settings_upload_and_records_nothing`). That both clients
send `0x4370` when a match ends normally is INFERRED (the sender has three
callers, read; which screen calls each is not).

## PES5 on two retail clients, 2026-10-06

Every PES5 item built and not run, checked with two clients. What was wrong
was read out of `pes5.exe` (objdump on the executable, the headless Ghidra
pipeline on an import of it, and the running clients' memory read through
`/proc/<pid>/mem` from a privileged container, which needs no ptrace
ancestry). Keys: the settings file's key map is the PS2 pad
order, so Start is Space, R2 is C, square A, circle D, triangle W, cross X.

### The friend and block lists (READ)

- The client keeps its lists in two places: the network state's 70-entry
  list at `+0x95c8` (count, friends, blocks, then 24-byte entries of i32
  profile, u8 flag, name[16]) and the screens' lists at `0x3b7a6e4` (50
  friends) and `0x3b7ad80` (20 blocks), rebuilt from the first by
  `0x493590`. That rebuild runs on the `0x4506` and `0x4509` events
  (`0x49a02c`, `0x49a09d`) and when the data screens load (`0x47a86f`).
- `0x3082` (`0x83af80`, u32 status) empties the network-state list and each
  `0x3084` (`0x83e0b0`) appends rows of i32, u8 (0 friend, anything else a
  block), name[16], up to 70. They answer `0x3080` (`0x83af20`, a u32, sent
  by the login steps at `0x49823e` and again after an unblock, OBSERVED).
  Answered from the fixed table with no rows, every login started with
  empty lists.
- `0x4524` appends to the network-state list only, so an entry that arrives
  after `0x4506`/`0x4509` reaches the screens at their next rebuild. The
  World now sends the entries first.

### Status of a friend or a search hit (READ, OBSERVED)

`0x4795c0` (friends) and `0x4796d0` (search hits) compute the status the
screens' script shows. Both take the u16 in the record (`0x4582` row `+4`,
`0x4602` record after the name): 0 is "Logout"; otherwise it is looked up
(`0x490ab0`) among the server list's entries by their last u16 (`+0x3e`),
which for this server's main PES5 entry is 2 (read out of a running
client). Then the state byte after the two strings: 2 gives status 4, 3
gives 5, 4 and 5 give 6. On screen: 4 is "Match Lobby" over the lobby name
(the converters `0x4a6f90`/`0x4a7140` copy the lobby name only at state 2),
5 "Network menu", 6 "Competition". The room name is copied whenever it is
not empty. Sent: 2 for a player in a lobby or a room (a room's match phase
is not in `PlayerLocation`, so "Competition" is not used, CHOSEN), 3 for a
friend online in no lobby, 0 with server id 0 when offline.

### The ranking pages (READ)

`POST http://%s%s%s HTTP/1.0` (`0x840609`) with `pes5web.winning-eleven.net`,
`/pes5ec/` and one of `ranking/we9getrank.html`, `ranking/we9RankingCup.html`,
`ranking/we9RankingGoal.html`, `ranking/we9RankingAss.html`,
`pinfo/send_player_info.html` (`0xb18104`, five entries). Bodies
(`0x8404ce`..`0x84059c`): `type=%d&division=%d&from=%d&records=%d&pid=%d`,
`evid=%d&limit=%d&offset=%d&pid=%d`, `evid=%d&offset=0&limit=%d` (twice) and
`player_id=%d`. The reply is read into `0xfff638` (0x2800 bytes, headers
included), needs status 200 (`0x8408d0`), and goes to one parser per kind
(table `0x840b08`: `0x840800`, `0x83fc10`, `0x83ff90` twice, `0x840110`).

`we9getrank.html` (`0x840800`): ten header lines, one parser each from
`0xaed20c` (filler, `count/total`, a date read as six numbers, four
thresholds, five lines of three numbers, the player's own row of a name and
three numbers), then exactly `count` records of ten `strtok` fields (rank,
profile id, name into 16 bytes, points, played, wins, draws, losses, a u16,
a u16 division) into 100 slots of 48 bytes (`0x83f550`; getters
`0x4c3ca0`..`0x4c40c0`). OBSERVED: the u16 is drawn in the StrkRec column;
division 0 is Amateur, 5 every division; Overall Rankings, the forecast and
Division Rankings each send `type=0`. The forecast draws the player from
the own row and a boundary "Points 0" from data this server sends as zeros
(which header line is not read). The other four pages are not served.

### Mail (READ, OBSERVED)

- `0x4790` (`0x83ad80`: mail id, u8) is sent by `0x479820` as it sets the
  mail's per-mail byte (`+0x23c`); `0x47a0` (`0x83ae40`: mail id, u8, u32)
  is Delete, the u8 1 from the inbox screen (`0x4798e0`) and 0 from the
  outbox (`0x477de1`), the u32 the other party. `0x47a1` (`0x83aed0`) reads
  one u32 status.
- One `0x4780` fills both folders: `0x4a8810` files each ring record by bit
  10 of its u32 after the date (`0x477c80(x, 10)`): set, the outbox
  (`+0x9e38`), clear, the inbox (`+0x4`), 25 records of `0x654` bytes each,
  counted without a bound. Sent records carry the recipient where received
  ones carry the sender (the outbox's Delete sends that id back).

## PES5 follow-up, 2026-10-06

The items the run above left open. Addresses are in `pes5.exe`; the
headless Ghidra pipeline on an import of it and objdump read them.

### The profile an account is listed as

Friendships and blocks are between accounts; PES5's lists are of profiles.
The World lists an account as the profile it last selected, and a restart
seeded it from the account's first profile. `Event::ProfileChosen { user,
profile }` is now written on every selection (table `last_profiles`) and
`Stored::seed_world` lists each account as it, falling back to the first
profile for an account that never selected one here. A remove or unblock
names the profile the client was shown; `account_for_listed_profile` now
also matches any profile of a friend's or blocked account, so a list drawn
under one profile is acted on after the account is listed as another.
OBSERVED: fiveb/fivec's account logged in as fivec, the gate restarted, and
fivea's Friend List showed fivec; removing it worked. PES6 uses the same
World and storage.

### The forecast's boundaries (READ, OBSERVED)

`0x83f750` stores the three numbers of each of `we9getrank.html`'s five
three-number header lines at `+0x1c`, `+0x28`, `+0x34`, `+0x40`, `+0x4c` of
the page header. The only reader is `0x4d2cb0`, which fills the forecast's
table at `0xfd2be8`: `T[0..3]` = the third number of lines 5, 4, 3, 2,
`T[4]` = 0, the player's points from the own row (`+0x6c`), the player's
band `4 - division` from the own row's u16 at `+0x70`, and the player's
games from their record on the page. Then:

- `0x4d1ff0`: with ten games or more, the forecast band is the highest `i`
  from 3 to 1 whose `T[i]` the points do not exceed, else 0; under ten, 4.
- `0x4d23b0`: the arrow is promotion when the points exceed `T[band]` (or
  the band is 4), relegation when they do not exceed `T[band + 1]`, else
  none.
- `0x4d2030`: the player's place on the bar within the band, with `T[0]`
  raised to the points and `T[4]` lowered to them when beyond.
- `0x4d21a0`: draws `T[0..3]` as the "Points" labels.

The first line and the first two numbers of every line are read by nothing.
On screen the bands are Division 1, Division 2, Division 3A, Division 3B
and, under them, Amateur. Sent: `0,0,0`, `0,0,449`, `0,0,599`, `0,0,749`,
`0,0,1000`: each boundary one below this server's thresholds (750, 600,
450), since the client compares "more than"; the top is the points cap
(CHOSEN). OBSERVED: "Points 749" between Division 1 and 2, "Points 449"
between 3A and 3B. The client has no boundary between 3B and Amateur: a
player with ten games and under 250 points is forecast 3B while this server
keeps them in division 0.

### The other ranking pages (READ)

The request table at `0xb18104` and the builder `0x840430` know five pages
(kind 0 to 4). The ranking module's one request object is made by
`0x4c4300` (two callers, both storing it at `0xfb93b8`) with kind 5, and
its only request builder, `0x4c4b80`, sets kind 0 (`0x4c4c2e`); the two
other object slots at `0xfb93bc` are only ever cleared (`0x48bae6`). So the
client never asks for `we9RankingCup.html`, `we9RankingGoal.html`,
`we9RankingAss.html` or `pinfo/send_player_info.html`, and no screen draws
them. Their parsers: `0x83fc10` (a filler line, `a/b` with `a` at most 100,
a title of at most 31 bytes, then records of ten fields by `0x83fa30`),
`0x83ff90` (three header lines through `0x83fd90`, the second a number and
the third a title, then up to 100 records of six fields by `0x83fe10`) and
`0x840110` (one record of exactly 27 comma-separated fields: i32 id, a name
of at most 16 bytes, then numbers and a final byte). They are served in
those shapes, empty, with the player page naming the profile (CHOSEN).

### Mark read (READ, OBSERVED)

`0x47cc40` opens a mail; when its flag (`+0x23c` of the screen's copy,
`0x477b50`) is clear it calls `0x479820`, which sets the flag and sends
`0x4790` (mail id, u8 1). `0x4a7020` builds that copy from the `0x4784`
record with `+0x23c = (record u8 == 1)`. So the record's u8 is "read".
`0x4790` is now `Command::ReadMail` on the inbox, which marks the mail
(`Mail::read`, `Event::MailRead`, column `mail.read`) and is answered
`0x4791` 0; another player's mail is refused on `0x4791`. OBSERVED: opening
a mail sent `0x4790` and stored it read; reopening the inbox sent none.
PES6's record keeps 0 there, because which state its 1 means is not read.

### Withdrawing an offer and a drop mid-match (OBSERVED)

The asker's room handler polls the pad while its offer waits (`0x487049`)
and on mask `0x1000`, triangle, calls `0x494920`, which sends `0x450b`.
Run: the target's "Accept request?" turned into "Unable to add to Friend
List." on `0x450d`, and the asker was back in the room. A second offer was
accepted.

One client's process killed in the first half of a room match: the server
sent `0x4375` to the other at once; that client reported an abnormal
`0x4370` about 20 s later and came back to its room screen. The match was
stored with the dropper as `abandoned_by`. Whether `0x4375` or the client's
own peer timeout ended its match is not separated.

### "Competition"

`PlayerLocation::in_match` says the room's match is under way
(`MatchPhase::Playing`); PES5 friend rows and search hits then carry state 4,
which the client draws "Competition" (seen earlier). Tested in
`pes5_social_wire.rs`; not seen in this run, since both clients were in
the match.

## Superset re-audit, 2026-10-05

A second handler-by-handler audit of every PES5/PES6 behaviour identified,
against this server's code at `2000647`. Static only: no
client was run. A fact below is **inferred** unless marked READ (read from
the PES5 or PES6 client image) or observed. Each gap carries an id; the work
list is the development log, which holds the full spec of each item
under the same ids.

### PES5, WE9, WE9LE

- G-P5-1 (fixed 2026-10-05): `0x432a` (room exit) outside a room got no reply. The client routes
  `0x432b` (parser `0x83c920`, READ). Gap: answer `0x432b` with 4 zero bytes.
- G-P5-2 (fixed 2026-10-05): `0x4370` (match exit) outside a room got no reply. Gap: answer
  `0x4371` with 4 zero bytes.
- G-P5-3: `0x4325` from a seated occupant left them in the room. Fixed
  2026-10-05: it is leaving: owner `0x4324`, lobby `0x4306`/`0x4222`, sender
  `0x4326` zeros, an emptied room closed with `0x4305`. READ: the client's
  sender `0x83c090` is called only from the challenge-wait screen (cancel
  button `0x48a1b9`, timer `0x48a30d`).
- G-P5-4 (fixed 2026-10-05): which matches are recorded, the disconnect start and the
  default disconnect policy. `0x3087` is the settings upload (READ); the last
  `0x4370` records the match, and under `Discard` one abnormal exit
  discards it.
- G-P5-5: a room could not start again after an unconcluded match. Fixed
  2026-10-05: a `0x4366` team pick resets the match (score, start time, exit
  flags; sides and teams kept).
- G-P5-6 (fixed 2026-10-05): no option to replace the `0x4202` reported
  address with the TCP peer's.
- G-P5-7 (fixed 2026-10-05): `0x4600` player search answered markers with no
  rows. READ `0x83b8c0`: 89-byte records (i32, name[16], u16, string[32], u8,
  string[32], u8, u8), up to 100.
- G-P5-8: `0x4580` friend list sent markers with no `0x4582` rows. Fixed
  2026-10-05 from the parser `0x83b6f0` (READ): 73-byte status rows.
- G-P5-9, G-P5-10: friend add/remove and mail on ids the client does not route.
  Fixed 2026-10-05 (see "Friends, mail and profile selection" above).
- G-P5-11: a refused profile select on `0x3041`, which the client does not
  route (READ). Fixed 2026-10-05 for PES5.
- G-P5-12: `0x0003` on the news port logged as unhandled. Fixed (see above).
- G-P5-13 (fixed 2026-10-05): chat history kept lobby lines only and replayed them on the next
  `0x4210`. Now 50 lines per lobby including private and server lines,
  replayed 3 s after `0x4202`, a room exit, an accepted challenge and a
  match start.
- G-P5-14 (fixed 2026-10-05): no daily "Date:" SYSTEM line and no 5-day history purge.
- G-P5-15 (fixed 2026-10-05): the user cap was a gate notice only; logins
  are now refused at capacity.
- G-P5-16 (fixed 2026-10-05): no maintenance mode.
- G-P5-17 (fixed 2026-10-05): `0x4200` byte 0 was ignored. READ: it is the game's language
  (`GetLocaleInfoA` or the language setting); `[access]
  compare_game_language` refuses a challenge across two.
- G-P5-18 (fixed 2026-10-05): `0x4364` match time is accepted from the owner only; from
  anyone under `[rooms] match_time_from_anyone`.
- G-P5-19 (fixed 2026-10-05): the roster hash from `0x3003` is not stored per account.
- G-P5-21 (fixed 2026-10-05): a refused `0x4323` sent a 4-byte `0x4330`; the
  client's parser reads a 16-byte name and a 32-byte room name (READ,
  `0x83c2e0`). Now silent.
- G-P5-22 (fixed 2026-10-05): no login access log.

### PES6, WE2007: login, profiles, lobby, chat, friends, mail

- G-P6L-1: `0x3020` cut the name at 16 bytes; the client sends 48 (READ).
  Fixed 2026-10-05.
- G-P6L-2: `0x3042` carried a 16-byte name; the client reads a 396-byte
  record (READ). Fixed 2026-10-05.
- G-P6L-3: `0x4101` was 41 bytes; the client reads 96 (READ). Fixed
  2026-10-05, group name at offset 45.
- G-P6L-4: a refused profile select went out on `0x3041`, which the client
  does not route (READ). Fixed 2026-10-05: `0x3042` with `ffffffff`.
- G-P6L-5 (fixed 2026-10-05): `0x4600` search answered no entries; the client
  reads 158-byte records (READ).
- G-P6L-6 (fixed 2026-10-05): the user cap was not enforced at login.
- G-P6L-7 (fixed 2026-10-05): bans were exact addresses only.
- G-P6L-8 (fixed 2026-10-05): a full lobby was refused with `ffffffff`; now `ff ff fe 09 01`
  (the client reads the u32 status only, READ `0xb6a5e0`).
- G-P6L-9 (fixed 2026-10-05): chat history kept lobby lines only (see G-P5-13).
- G-P6L-10 (fixed 2026-10-05): no daily SYSTEM date line.
- G-P6L-11 (fixed 2026-10-05): no operator broadcast or scheduled shutdown
  from the panel.
- G-P6L-12 (fixed 2026-10-05): empty lines are relayed; no in-game admin commands.
- G-P6L-13 (fixed 2026-10-05): no maintenance notice on `0x2008`.
- G-P6L-14 (fixed 2026-10-05): no observed peer address option on `0x4202`.
- G-P6L-15 (fixed 2026-10-05): `0x3052` was 71 zero bytes; the client reads 75 with a date at
  offset 26 (READ). Now sent so, with the server's time.
- G-P6L-17: `0x0003` on the news port. Fixed.
- G-P6L-18 (fixed 2026-10-05): no friend list sync after a change; the client parses `0x4524` and
  `0x4525` pushes (READ), now sent.
- G-P6L-20 (fixed 2026-10-05): no login access log.
- G-P6L-21 (fixed 2026-10-05): whether lobby chat reaches players in a match is not configurable;
  now the lobby's `quiet_in_match`.
- G-P6L-22 (fixed 2026-10-05): `0x4103` medals were zeros; no cups.
- G-P6L-23 (fixed 2026-10-05): lobbies and the server name cannot be edited at runtime.
- G-P6L-24 (fixed 2026-10-05): no whisper by name (`/<name> <text>` on the private channel).
- G-P6L-26 (fixed 2026-10-05): no GeoIP continent lobbies.

### PES6, WE2007: rooms, matches, quick match

- G-P6M-1 (fixed 2026-10-05): no 10-second participation lockout after
  `0x4380` (`fffffdb6`).
- G-P6M-2 (fixed 2026-10-05): the `0x4364` roster refusal was 4 bytes, not 6
  (READ `0xb717c0`), and no SYSTEM line named the mismatch.
- G-P6M-3 (fixed 2026-10-05): duplicate room names cannot be refused by configuration;
  now `[rooms] unique_names`.
- G-P6M-4 (fixed 2026-10-05): no `0x4331` player-left for PES6. READ
  `0xb713b0`: u32 status, u32 profile id, u8 (unused); now sent.
- G-P6M-5 (fixed 2026-10-05): no `0x434c` on an implicit owner change.
- G-P6M-6 (fixed 2026-10-05): `0x4345` does not replay stored `0x436e` settings.
- G-P6M-8 (fixed 2026-10-05): no lag-out PIN arbitration option; now `[rooms] lag_policy = "pin"`.
- G-P6M-9 (fixed 2026-10-05): no walkout arbitration option; now `[disconnects] record = "arbitrated"`.
- G-P6M-10 (fixed 2026-10-05): no extra match fields or live match status.
- G-P6M-11 (fixed 2026-10-05): no maintenance refusal of rooms.
- G-P6M-12 (fixed 2026-10-05): no cups fed by room matches.
- G-P6M-13 (fixed 2026-10-05): the roster check was global, not per lobby.
- G-P6M-14 (fixed 2026-10-05): no observed peer address option.
- G-P6M-15 (fixed 2026-10-05): `0x4369` captains were the first two non-empty slots, not slots 0
  and 1 by position.

### Rankings, points, divisions, statistics

- G-RANK-1 (fixed 2026-10-05): rank and recent teams were missing from
  `0x4103` after a `0x4100` select.
- G-RANK-2 (fixed 2026-10-05): no public stats service.
- G-RANK-3 (fixed 2026-10-05): a rank tie needs equal points and play time; WE9 and WE9LE pool
  apart from PES5. Ties on points alone are `[ranking] ties = "points"`;
  WE9 and WE9LE now pool with PES5.
- G-RANK-4 (fixed 2026-10-05): history, standings and account stats were
  admin-only.
- G-RANK-5 (fixed 2026-10-05, the cup ranking page still empty): no cups or
  medals.
- G-RANK-6 (fixed 2026-10-05): a PES5 disconnect counts from kickoff, not from the team pick.
- G-RANK-7 (fixed 2026-10-05): the default disconnect policy is `Score`; discard is the
  alternative, chosen with `[disconnects] record = "discard"`, and now also
  discards a PES5 match one side left abnormally.
- G-RANK-8 (fixed 2026-10-05): no seasons for fixed-binary titles.
- G-RANK-9, G-RANK-10, G-RANK-11 (fixed 2026-10-05): one points and rating rule; the rating is 0
  in the lobby player record. Now selectable under `[ranking]`.
- G-RANK-12 (fixed 2026-10-05): no automatic disconnect sanctions.
- G-RANK-13 (fixed 2026-10-05): no ladder with team bonus and regular-time scoring; now
  `[ranking] points = "ladder"`.

### Admin, web, moderation, storage, configuration

- G-ADM-1, G-ADM-2 (fixed 2026-10-05): no CIDR or prefix bans; no ban check
  at registration.
- G-ADM-3, G-ADM-4 (fixed 2026-10-05): no runtime toggles (debug, stored settings, roster
  check); the user cap is settable since 2026-10-05.
- G-ADM-5 (fixed 2026-10-05): no log tail. G-ADM-6 (fixed 2026-10-05): process info is uptime only.
- G-ADM-7 (fixed 2026-10-05): no unauthenticated stats service.
- G-ADM-8 (fixed 2026-10-05): no public lobbies, history or standings pages
  or banner.
- G-ADM-9 (fixed 2026-10-05): the online list shows no address. G-ADM-10 (fixed 2026-10-05): the account
  page lacked draws, points, division, rank, streaks, disconnects and play
  time.
- G-ADM-11 (fixed 2026-10-05): no account soft delete and restore.
- G-ADM-12 (fixed 2026-10-05): no per-lobby `show_matches` and
  `check_roster_hash`.
- G-ADM-13 (fixed 2026-10-05): no runtime lobby or server name editing.
- G-ADM-14 (fixed 2026-10-05): no broadcast or scheduled shutdown from the
  panel.
- G-ADM-15 (fixed 2026-10-05): no maintenance mode. G-ADM-16 (fixed 2026-10-05): no daily date line.
- G-ADM-17 (fixed 2026-10-05): no in-game admin commands.
- G-ADM-18, G-ADM-19 (fixed 2026-10-05): bans have no expiry; no warnings or automatic sanctions.
- G-ADM-20 (fixed 2026-10-05): no login access log or multi-account report.
- G-ADM-21 (fixed 2026-10-05): no extra match record fields.
- G-ADM-23 (fixed 2026-10-05): no server address auto-detect.
- G-ADM-24 (fixed 2026-10-05): no STUN address overrides for LAN-bound sockets or split horizon.
- G-ADM-25 (fixed 2026-10-05): CD keys were linked without normalisation.
- G-ADM-26 (fixed 2026-10-05): no cup administration. G-ADM-27 (fixed 2026-10-05): no admin system mail.
- G-ADM-32 (fixed 2026-10-05): no GeoIP lobbies. G-ADM-37 (fixed 2026-10-05): a recorded match cannot be edited or
  deleted, and a profile cannot be renamed. G-ADM-38 (fixed 2026-10-05): no signup approval
  queue. G-ADM-39 (fixed 2026-10-05): no localised server messages.

### Behaviour deliberately not followed

- A refused profile select on `0x3041` and the inbox on `0x4781`/`0x4783`:
  neither client routes them (READ).
- The `0x3052` date at offset 36: the client reads it at 26 (READ).
- A refusal of `0x4102` on `0x4104` and block failures on `0x4522`/`0x4524`:
  the client does not route them as replies.
- Friend and inbox ids `0x4584`-`0x458a`, a `0x4784` request, a 217-byte
  `0x4782` row, and a `0x2202` in server-record shape: they contradict the
  client's message table.
- Comparing an int with bytes in the `0x3088` slot test (every blob lands in
  slot 2) or in PES5's `0x4370` exit flags (a mutual disconnect is never
  detected).
- A PES6 disconnect path that never counts disconnects or applies the loss,
  and a PES6 rating that is always 0.
- A capacity check that drops an already-online player moving between
  services, and a prefix-ban mask that counts non-zero octets instead of given
  ones.
- A wrong-password `0x4320` that falls through to a second `0x4321 0`; a
  `0x4345` that re-sends the requester's `0x4330` once per occupant; no room
  capacity check; hidden stats resetting every player's points on the next
  match.
- Points of 5 + 7 per goal that never fall (quintile divisions are the
  `division = "quintiles"` option), constants
  inside the `0x3012` name, a `0x436b` first byte of 1, and charging a
  disconnect at the formation screen: arbitrary choices with no client basis.
- Play time wrapping at 24 hours, streaks that skip 2v2, a banned player's
  `0x4310`/`0x4320` answered with nothing (the client waits forever), and a
  password hash used as a cookie.
- An admin JSON API that answers before checking credentials and publishes
  player addresses and reset tokens.
- Registration hashing `MD5(serial || user "-" password)`: a real PES6 client
  sends `MD5(key || password)` under Blowfish (observed 2026-09-29), which
  this server follows.

## PES5 has a Quick Match menu entry, 2026-10-09

OBSERVED on screen: the Network menu lists Quick Match, and Play game sends
`0x4a00` (`QUICK_MATCH_LEGACY`). The server's `0x4a01` status 1 shows
"Could not find an opponent." The earlier reading of the message table
looked only for PES6's `0x60xx` ids and concluded wrongly that PES5 has no
quick match. Open: the `0x4a0x` replies for a successful search, read from
the client, and pairing two clients.

### What the client does with a quick match (READ, 2026-10-09)

Decompiled from `pes5.exe` with the headless pipeline on a plain PE import
(no analysis; `DecompileList.java` creates each function on demand). The
output is in `quick-match-*.{c,s}`.

Messages (all integers big endian, readers `0x846e50` u32, `0x846e10` u16,
`0x846da0` u8, `0x846f80` raw):

| Id | Direction | Body | Meaning |
|---|---|---|---|
| `0x4a00` | client | empty | Play game: start a search (sender `0x83d100`) |
| `0x4a01` | server | u32 | answer to the search; 0 accepted, anything else is a refusal |
| `0x4a02` | client | empty | cancel (sender `0x83d1a0`, wrapper `0x4a7670`) |
| `0x4a03` | server | u32 | the search ended; 0 is the answer to a cancel |
| `0x4a04` | server | u32 | an opponent was found when the u32 is 0 |
| `0x4a10` | client | empty | ask for the opponent (sender `0x83d290`, wrapper `0x4a7730`) |
| `0x4a11` | server | 138 bytes | the opponent record, below |

The search settings (the menu's "Game settings") are not sent: 0x4a00 and
0x4a10 have empty bodies and no other quick match id is sent. The menu
values are kept by the client and used when it builds the match settings
(`0x4961e0`). A server cannot pair on them.

The controller is `0x4a7c20`, state in slot `0x73`. After the lobby steps
(`0x4a7830` sends `0x4200` and `0x4202`, already answered), state 4 runs
`0x4a4ca0`, which sends `0x4a00` and waits up to 7200 frames (`0x1c20`, two
minutes at 60 Hz) for `0x4a01`:

- `0x4a01` with 0: state 5, "searching". Any other value: state `0x14`, the
  end path that disconnects and returns to the menu with "Could not find an
  opponent" (OBSERVED with status 1).
- State 5 pops events. `0x4a04` with 0: state 6, which sends `0x4a10` and
  waits in state 7. `0x4a04` with a value, `0x4a03` with any value and
  `0x4a11` in state 5: the end path. A cancel (flag slot `0x74` set by the
  menu) sends `0x4a02` in state `0xc` and waits in state `0xd`: `0x4a03`
  with 0 ends cleanly (state `0xe`); `0x4a04` with 0 resumes as a pairing.
- State 7: `0x4a11` (its status is stored as 0 by the dispatch at
  `0x84348e`) goes to states 8, 9, 10, `0xb`, which copy the record into the
  match state and return 4 to the menu code. `0x4a04` with 0 again re-sends
  `0x4a10`. `0x4a03` or a 2-minute silence ends it.

`0x4a11` body (parser `0x83d2e0`, INFERRED field meanings, read order and
widths are READ): u8 host flag (nonzero: `0x494790`, which sets the byte at
`0x3b7c9ba` to 1; zero: `0x4947b0`, sets it to 0), u32 id, 16-byte name,
u8, u32, seven u16, u32, u32, u16, u32 (two u16 halves), u32, fifteen u16,
16 bytes, 32 bytes, u8, u8. The leading id, name, u8, u32 and seven u16
match the order of this project's profile detail record (id, name, division,
points, games, wins, losses, draws, streaks, disconnects), and the getter at
`0x492640` treats an id of 0 as "no opponent", so the record is the
opponent's profile. The 16 bytes and 32 bytes after the fifteen u16 are
copied to `0x3b7c9bb` and `0x3b7cb7c` (the opponent's name for the screens,
and a text field).

After the record the host (`0x3b7c9ba` is 1) builds the match settings
(`0x4961e0`: tag `0x101`, `0xe`, three random bytes from `timeGetTime`) and
sends them with `0x4350` (`0x4952b0` -> `0x83ce70`), the room settings
relay. The guest sends nothing there (`0x4961e0` returns 4). The rest of the
match set-up therefore uses the room commands (`0x4350`, `0x4366`, `0x4360`,
`0x4368`, `0x4370`), not a quick-match id family as PES6 does.

### Two clients, 2026-10-09 (OBSERVED)

With only `0x4a11` after the pairing, both clients sat on "Now Loading" and
the host gave up after about 27 s with `0x4370` (abnormal exit): the host's
UDP datagrams (960 bytes) lay unread in the guest's socket on 5740. A room
match differs in what the server sends when a player enters: `0x4330` (the
packet the client adds a room member from, `crate::peer_notify_body`), then
`0x4321` and `0x4306`. Sending `0x4330` about the opponent right after `0x4a11`
took both clients from "Now Loading" to Select team (fivea against fiveb) and
into play on the same server run. Whether `0x4321` and `0x4306` are also
needed is not tested; the match was reached without them.

### Pairing design (CHOSEN)

Reuse the World's quick match (`Command::QuickMatch`, reservation room,
`QuickMatchPaired`, `Command::GetQuickMatch`) so two searchers pair as in
the other titles. One mode, no criteria, because the client sends none.
`0x4a00` -> `0x4a01` 0 to the searcher, then `0x4a04` 0 to both on pairing.
`0x4a02` -> `0x4a03` 0. `0x4a10` -> `0x4a11` with the other searcher's
profile; the host flag is set for the player who searched first.
`0x4a10` with the partner gone -> `0x4a03` with 1 (ends the search).

### Cancel and a partner leaving during setup, 2026-10-23 (OBSERVED)

Two clients. Play game sends `0x4a00` (`0x4a01` 0) and shows "Searching for
opponent. Please wait."; the triangle key sends `0x4a02`, answered `0x4a03` 0,
and the menu returns to Play game. A new search by both then pairs normally
(`0x4a04`, `0x4a10`, `0x4a11`, `0x4330`, `0x4350`) and both reach Select team
with a countdown. One client closed there: the server sent the other `0x432b`,
`0x4331`, `0x4306` and `0x4221`; the survivor's screen reads "fiveb has
completed a match." and keeps counting; about 20 s later it sends `0x4370`
(`0x4371` 0), about 17 s after that `0x432a`, `0x4200` and `0x4202`, and it is
back at the Quick Match menu with no dialog. The `0x4a03` status 1 answer needs
the partner gone between `0x4a04` and `0x4a10`, a window of milliseconds, and
was not reached.

### Quick match results, 2026-10-10 (OBSERVED)

The World now seats the two reservation holders in the room when the host's `0x4350` arrives, the first searcher as its owner
(`seat_quick_match_holders`), because everything after it (team, ready, goals, leaving) is a room command and a reservation holder
is in no room to report anything. With that, a quick match played to full time was stored (match 125: ranked, 0-0, duration
1312 s). Open: neither client sent `0x4370` at the result screen; "Exit match series" sent `0x432a`, so the server records the match as
forfeited by the first player to leave (`abandoned_by`, last period FirstHalf). A full-time exit is not told from an early one yet.

## PES6 group requests answered with the default status, 2026-10-14

The four requests `0x5087`, `0x5089`, `0x508b` and `0x50a7` are no longer seams. Layouts are READ from the client's senders and reply
parsers (`STATUS.md`, same date). `0x508b` (unban, by ban-list row id) and `0x50a7` (withdraw a handover offer, inferred) change World
state; the ban list `0x508e` now lists the banned. `0x5087` (u16) and `0x5089` (u32) are board-post requests that are acknowledged
once the sender is in a group; their effect is open.

## Superset re-audit, 2026-10-16

A third audit, static, of every PES5/PES6 behaviour identified, against
the code at `832d370`. Every request id identified is handled here
(guarded by `tests/gap_report.rs`), and a spot check of 17 gaps fixed on
2026-10-05 found each still in the code. The ids skipped in the 2026-10-05
list (G-P5-20, G-P6L-16, G-P6L-19, G-P6L-25, G-P6M-7, G-ADM-22, G-ADM-28 to 31,
G-ADM-33 to 36) were never written anywhere in this repository's history:
they were folded into neighbouring ids when that audit was merged and are
void. The work list is the development log.

Blocks play, conditionally:
- G-ADM-40 (fixed 2026-10-16): a STUN CHANGE-REQUEST was dropped unless
  `stun_alternate` was set, and the default was empty. OBSERVED on a retail
  PES6 client: its network test sends a binding request with change-address
  and change-port, retries it about 20 times, then shows "Unable to transmit
  using UDP port 5730" and goes no
  further. STUN now also listens on the next port by default, answers from
  there, and the same client went on to the server notice.

Visible:
- G-P5-23: names, room names and chat are decoded with `from_utf8_lossy`, so
  non-UTF-8 bytes become U+FFFD: accented or Cyrillic text is mangled,
  distinct names collapse into one for the uniqueness check, and a 32-byte
  room name can outgrow its limit. The references keep the bytes. PES5 and
  PES6. OBSERVED 2026-10-16 on PES6's player-file name entry: typed `é`
  and `ü` (as key names and as text) never reached the field while ASCII did,
  so this PC client sends only ASCII names through the keyboard. OBSERVED the
  same day: a lobby name sent as UTF-8 ("Café éüñ À") renders correctly in
  PES6's lobby list, so PES6's text is
  UTF-8 and decoding it as UTF-8 is right; the references' raw bytes hold
  nothing this server loses. PES5 the same.
  Closed for both.
- G-P5-25 (fixed 2026-10-19, corrected 2026-10-23): PES5 room passwords are
  checked on `0x4320`. READ: the client's sender (`0x83be90`) writes the room
  id, sixteen bytes from a caller buffer, then the ping byte, so bytes 4..20
  are the password. A room with a password refuses a challenge whose field
  differs with `0x4321` status `ff ff fd da` (the code for a wrong room
  password); a room without one ignores the field.
  OBSERVED 2026-10-23 on two clients: the client asks for a password only when
  the room record's byte at wire offset 64 is nonzero (the fourth of the four
  bytes after the two eleven-byte player slots; parsers `0x83bc10` and
  `0x83c480` store it at entry offset `0x2f`, tested by `0x4a6070` before the
  challenge is sent). The server had set only the flag at offset 5, so the
  client sent an empty password and showed "Match cannot take place at present."
  With offset 64 set the room row shows a lock, Yes on "Challenge this player?"
  opens "Enter password." with a text field, the typed bytes arrive in
  `0x4320` bytes 4..20, a wrong password gets `0xfffffdda` and the generic
  "Match cannot take place at present." (the client maps every unlisted
  status to that message; the owner sees nothing), and the right one proceeds
  to General Settings on both. The create form's Password field takes typed
  keys and is committed with the keypad Enter.
- G-RANK-14 (fixed 2026-10-16): `[ranking] rating = "lifetime"`, the
  performance over every season (closed seasons carried in
  `PlayerStats::past`, back-filled from the season history), drives the
  rating, a `division = "rating"` division and the Rating board.
- G-RANK-15 (fixed 2026-10-16): under `points = "performance"` a walkout was
  penalised twice; a recorded walkout now enters the match count once.
- G-RANK-16 (fixed 2026-10-16): `[ranking] team_matches = "ignore"` counts
  only 1v1 matches toward a player's own record; "count" stays the default.
- G-RANK-17 (fixed 2026-10-16): `/standings` lists two-player sides from
  the last 90 days' 2 vs 2 matches, five or more, by performance points.
  The page now also leaves banned and deleted accounts off (G-RANK-18).
- G-RANK-18 (fixed 2026-10-16): banned or deleted accounts stayed on the
  rankings; their profiles now leave every board (in-game pages and
  standings), their records kept.
- G-RANK-19 (fixed 2026-10-16): `[ranking] ladder_daily_pair_cap`
  stops a pair's ladder scoring after N matches a UTC day (0, no cap, is the
  default), and a lobby's `ranked = false` makes
  it a training lobby whose matches are recorded and ranked for nobody,
  ladder included.
- G-RANK-20 (rule fixed 2026-10-16): `[ranking] rating = "category"`, a
  rule (base 20, floor 2, 30% of the gap for beating a higher
  rating, loser x0.9, gap cap 200, a draw moves only the gap). Rank-quintile
  divisions (fixed 2026-10-19 as an option): `[ranking] division =
  "quintiles"` splits the ranked players into five equal groups by rank,
  top fifth in division 4; ties share the best one's division, a player with
  no counted match is in 0, and the ranking pages send thresholds that match.
  The default, `"points"`, keeps 250/450/600/750.
- G-ADM-41 (fixed 2026-10-16): `/standings` takes `?country=XX` (the
  account's country), `?group=<id>` and `?view=alltime` (every season's
  results together), with a form; ranks are within the filtered list.
- G-ADM-43 (fixed 2026-10-16): `/standings` ends with a disconnect table:
  each ranked player with a disconnect, the last 7 and 30 days, total and
  share.

Admin-only:
- G-P5-30 (covered 2026-10-16): `rating = "lifetime"` with
  `division = "rating"` derives the division from the lifetime rating.
- G-P6L-29 (fixed 2026-10-16): an admin enters a continent-restricted lobby
  from anywhere.
- G-ADM-45 (fixed 2026-10-16, admin pages): `[patches]` names roster
  hashes; an account's admin page shows its latest hash by name. Match
  pages carry no hash (a match record keeps none).
- G-ADM-46 (ladder fixed 2026-10-16): editing or deleting a match now takes
  back its ladder step and scores the edited match. Fixed 2026-10-19: the
  admin matches page has two optional regular-time boxes; goals beyond them
  are recorded as extra time and `MatchExtra::regular_time` follows. Blank
  boxes keep the whole score in the first half.
- G-ADM-47 (fixed 2026-10-16): `login_log`, `disconnect_log` and
  `admin_audit_log` are purged with the chat log, after
  `[chat] other_logs_retention_secs` (180 days).
- G-ADM-48 (fixed 2026-10-16): `[ranking] inactive_after_days`
  leaves an account idle that long off every board until it logs in again
  (it can still log in). With `[web] signup_approval` and `[email]`, each
  admin with a verified address gets a daily mail linking every account
  that waits, and none when nothing waits.
- G-ADM-53 (fixed 2026-10-16): `[access] auth_url` asks an operator's page
  `?ip_address=<ip>` for `username|access` and refuses a game connection
  below access 1 (failures count as 0), cached a
  minute.
- G-ADM-55 (fixed 2026-10-16): a logged-in session's end is logged
  (`Event::LogoutRecorded`, `login_log.kind`), shown on the admin logins
  page.
- G-ADM-56 (fixed 2026-10-16): `stun_rtt_port` runs a round-trip responder
  in a plain UDP protocol (`RTT-HELLO`, twenty
  `RTT-PROBE n`, round trips logged). Off by default.

Cosmetic:
- G-P5-24 (covered): each is an option here (`compare_game_language`,
  `require_roster_hash`, `one_login_per_account`); only the defaults differ.
- G-P5-26 (fixed 2026-10-16): `[rooms] default_match_minutes` (10).
- G-P5-27 (fixed 2026-10-16): `[rooms] match_time_always_ok` answers every
  `0x4364` with success (a refused one changes nothing) and sends the
  `0x4306` update to the sender too.
- G-P5-28 (fixed 2026-10-16): `[chat] relay_empty_lines` relays them.
- G-P5-29 (fixed 2026-10-16): game sockets get TCP keepalive after 900 s
  idle (`[limits] tcp_keepalive_secs`).
- G-P5-31 (fixed 2026-10-16): `[ranking] rank_unplayed` ranks it after the
  last ranked player.
- G-P6L-27 (fixed 2026-10-16): `[chat] swallow_commands` drops `!` and `#`
  lines no command took.
- G-P6L-28 (fixed 2026-10-16): `[messages] default_comment` ("{server}"
  is the server name) is given to a profile saved with an empty comment.
- G-P6L-30 (fixed 2026-10-16): `[limits] group_search_min_chars` (1).
- G-P6M-16 (fixed 2026-10-16): `[rooms] ignore_goals_between_periods` drops
  a goal reported in match states 0, 2, 4, 6, 8 or 10+.
- G-ADM-42 (fixed 2026-10-16): `/champions` lists each title's season
  winners with the dates the season ran (close times now stored,
  `season_dates`) and its hall of fame.
- G-ADM-44 (fixed 2026-10-16): `/matches` and `/matches/history` take
  `?player=` (part of a name) and `?page=` (100 a page), with a form and
  newer/older links.
- G-ADM-49 (fixed 2026-10-16, two of three): registration refuses a
  password equal to the username or containing "1234". Not followed: asking
  for the email twice.
- G-ADM-50 (fixed 2026-10-16): a player deactivates the account from the
  account page (game logins refused, off every board); a web login
  reactivates it.
- G-ADM-51 (fixed 2026-10-16): a banned-word ban's reason quotes the line.
- G-ADM-52 (fixed 2026-10-16): `/stats?format=xml` and
  `/users/online?format=xml` give a plain XML element and attribute layout
  (addresses left out, as everywhere in the public stats), and
  `/query?cmd=getNumPlayers|getLobbyList|getPlayerList[&lobby=N]` the
  pipe-delimited lines that existing widgets read.
- G-ADM-54 (fixed 2026-10-16): the admin rooms page emails a subject and
  text to every active account with a verified address that turned server
  announcements on (account page, off by default, CHOSEN). A 5xx to
  `RCPT TO` unverifies the address so it is not mailed again until
  confirmed; any other failure leaves it alone. Asynchronous bounces
  (a later delivery-status notification) are not read, since that needs a
  mailbox this server does not have.
- G-ADM-57 (fixed 2026-10-16): `stun_echo = true` echoes non-STUN
  datagrams on the STUN port. Off by default; PES6's
  network test needs only binding requests (OBSERVED).

Out of scope: manual result reporting into a web ladder, web leagues and
tournaments.

## PES6 four-participant match: who connects to whom, 2026-10-29

READ from the PES6 client (`pes6.exe`, Ghidra project `ghidra-pes6` and
objdump; no client was run for this section). Every address is the client's.
The question was why a match of four participants never reaches kickoff while
two participants with two spectators does.

### The room's address records and the link table (READ)

- `0x4346` (`0xb6c960`) closes the eight link objects and zeroes their ids,
  and zeroes the eight 184-byte address entries and the entry count.
- `0x4347` (`0xb707a0`) reads records until the packet ends, each a 32-byte
  name, a 16-byte address and port, a second 16-byte address and port, the
  profile id and three bytes (the second becomes the entry's position byte,
  the third its participation byte), files each by profile id and sorts the
  entries. One record per packet and several per packet both parse.
- `0x4348` (`0xb6ca20`) copies the ids of the eight address entries, in
  order, into the eight link slots (state 0) and into an eight-id table.
- `0x4330` (`0xb70260`) reads a four-byte lead and then the same record, adds
  or updates the address entry, puts the id in a free link slot and in the
  eight-id table. `0x4331` removes the id and closes the link.
- The per-frame link machine (`0xa64990`) takes every link slot whose id is
  not the client's own and appears in the address entries, resolves address 1
  and port 1, then address 2 and port 2, and opens a link object (`0x8c4500`).
  It never reads participation. So each client links to every room member it
  has been told about, by a run or an arrival. INFERRED: these links are the
  room's connection-quality bars (`0xaa1d10` and `0xaa1e90` turn a link state
  into the icon) and the 36-byte packets between all four clients that were
  seen before any match started.

### The match is a star around the first participant (READ)

- `0x4362` (`0xb71640`) fills a four-entry participant table (16 bytes each)
  from the first id array. For the k-th non-zero id it stores the second
  array's u32 at entry byte 4, the k-th trailing byte at entry byte 12, and as
  defaults the side byte (entry byte 8) as k mod 2 and the leader flag (entry
  byte 11) as k < 2; the count goes to the table's length. So a match of
  four starts as home, away, home, away with the first two leading, which is
  the Player Settings screen the four clients showed (OBSERVED: alfa and
  charlie home, bravo and delta away). The first participant listed is the
  host: the host index is set to 0
  by `0xa622c0` and no other direct write to it exists (`0xa63670` compares
  it with the client's own seat).
- The expected player count is the number of non-zero ids in that table
  (`0xa622c0`). A client's own seat is its index in the table (`0xa63550`).
- Session stage 1 (`0xa697f0`): a client whose id is in the table sets a
  24000 ms timer and takes mode 1 (host) when its seat is the host's, mode 0
  (client) otherwise; any other client (a spectator) sets 40000 ms and mode 2.
- Stage 2 (`0xa69d60`): the host listens on its UDP port. A client dials the
  host's address 1 and port 1, taken from the link slot of the address entry
  that `0xa65310` flagged as the first participant's.
- Stage 3 (`0xa69e90`): the host waits until the number of player slots in
  use equals the expected count. A client sends a join request (`0x8ba5f0`:
  type 4, seat as own index plus 1, own profile id, name, version `0x321956`)
  and waits for the answer. When the timer runs out either one sends the
  lag-out (`0xa644b0`, `0x437b`) and returns to the room. The 24 s matches
  the lag-outs seen about 24 s after the game settings.
- The host's join handler (`0xa68c30`) checks the version (answer 4), then
  looks the sender up in its player slots by source IP address only
  (`0x8ba1d0`). A hit answers 2 with the existing slot's id and creates
  nothing; no free slot answers 3; otherwise it creates the slot with the
  requested seat (`0x8ba230`) and answers 1. The request carries no address
  of the sender: the host trusts the UDP source.
- So four participants need four distinct source IP addresses as the host
  sees them; the second and later joiners behind one address are merged into
  the first's slot, the host never counts four and times out. INFERRED: a
  spectator joins without a slot of its own and is not counted (`0x51` of a
  slot is the role; the host counts slots whose role is not 2).

OBSERVED 2026-10-29 (four clients whose packets all carried one source IP
address, ports 5739, 5740, 5741 and 5995, before the room-list fix in
`be888191`): at the match start the three non-hosts each sent the host a
76-byte join request (type 4, seats 2, 3, 4 and their profile ids), the host
answered each with its 384-byte player table, but only one of the three
(charlie) went on to a longer exchange with the host, and the other two (bravo
and delta) then exchanged packets only with that one, none with the host or
with each other. INFERRED: that is what a host that maps the second and third
requests to the first joiner's slot produces. A later start, with every pair
probing, ended with three clients showing "Unable to connect with other
players.". What the same room does with four distinct source addresses is the
open check.

### Sides, leaders and who picks a team (READ)

- A `0x4369` slot is the participant entry's id, side, two flags and a
  leader byte (sender `0xb6d8e0`); `0x436b` (`0xb71be0`) files the same four
  bytes back and recomputes the home and away captain seats from the leader
  flags and sides.
- The client flags the lowest-numbered eligible participant of each side as
  that side's leader (`0xa60be0`). In match settings, when every participant
  is on one side the last one is moved to the other side as its leader
  (`0xa666f0`). Both happen on the client; the server only relays.
- The team-selection step (`0xa64180`) sends a pick only when the client's
  seat is a captain's (`0xa62810`) and otherwise finishes without sending.
  So in a 2 vs 2 the picks come from the two leaders, which are slots 0 and 1
  only when the sides alternate.

### Fixed in the server (CHOSEN where noted)

- A side assignment took slots 0 and 1 as the captains and moved the second
  to the other side if both named one side. That is right for the default
  arrangement above, and wrong once sides are changed: with alfa and bravo
  against charlie and delta the leaders are slots 0 and 2, and with all four
  moved to one side the client sends the last away as its leader (slots 0 and
  3). The away leader's pick was then refused as a non-captain and teams were
  never both chosen, so setup stopped at team selection. Not the cause of the
  failed run above, which used the default sides. The World now takes
  the flagged leader of each side as that side's captain and every other
  named slot as an extra on its own side (`SideAssignment::leader`, parsed
  from byte 7 of the slot). A request that flags no leader keeps slots 0 and
  1 as captains (CHOSEN, what the earlier captured match fits).
- Tests: `pes-world/tests/world.rs` (four players: arrivals and runs, the
  start notice in participation order with the host first, captains by
  leader for 2 vs 2 and 3 vs 1, the no-leader fallback) and
  `pes-era-fixedbinary/tests/match_play.rs` (the leader byte of an observed
  request, one leader per side wherever it sits, the four-id start notice).

### Not fixable from the server

Same source address for several participants. Nothing in a `0x4347`/`0x4330`
record changes the source address of a client's UDP packets; the record's
address only says where to send. Test with one distinct source IP per
client.
