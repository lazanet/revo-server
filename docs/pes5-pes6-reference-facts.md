# PES5 and PES6: inferred layouts

A read-only pass, 2026-09-29, to fill the gaps `docs/coverage.md`
lists for PES5, PES6 and (by inheritance) PES 2009, and to check this server's
fixed-binary encoders.

**Dated reference.** The layouts here were first read statically (2026-09-29)
and have since been tested on retail clients for PES5 and PES6; see
`docs/pes5-pes6-parity.md` for the status of each layout. An inferred layout shows what a client tolerated, not what it reads
(recorded traffic shows tolerance, not correctness; see `CONTRIBUTING.md`). Where a
layout has since been read from the client, the client wins; see
`docs/pes5-pes6-parity.md`. Where two layouts are in use, both are given.

Only facts were taken: packet ids, offsets, widths, value meanings, message
order and direction.

## Conventions

- All integers are big-endian, as everywhere in this era.
- Offsets are from the start of the packet body, after the 24-byte header.
  `a..b` is half-open: bytes `a` up to but not including `b`.
- "status" is a four-byte signed code, zero for success.
- "string N" is a NUL-padded byte field N wide.

## 1. PES6 group match entries (`0x5072`) and ban entries (`0x5090`)

**Not established.** No record for either is known.

| Request | Body | Known answers |
|-|-|-|
| `0x5070` | 4 bytes, group id | `0x5071` status 0 alone, or `0x5071` status 0 then `0x5073` status 0 |
| `0x508e` | not read | `0x508f` status 0 alone, or `0x508f` status 0 then `0x5091` status 0 |

Inferred meanings: `0x5070` a list of the group's matches, `0x508e` a list of
ban messages.

The only group-level match data in any known answer is the group info record
`0x5025` (position, points, matches, wins, losses, draws at record offsets
56..72), which `crates/pes-era-fixedbinary/src/groups.rs` already carries.

What would settle `0x5072` and `0x5090`: a client run, or reading the PES6
client's parser for those two ids.

## 2. PES6 player search results (`0x4602`)

Since read from the client (STATUS.md superset item 10). Request `0x4600`:

| Offset | Size | Type | Meaning |
|-|-|-|-|
| 0 | 1 | u8 | match type: `1` partial, `2` exact |
| 1 | to NUL | string | name (16 bytes is also read) |

Known answers: `0x4601` status 0 and `0x4603` status 0 with nothing between;
or group rows (group id 4, group name string 48, six per packet) on `0x4602`,
which cannot be a player layout. Search rules (inferred): a partial search
under four characters returns nothing, matching is case-insensitive, and at
most 50 rows are returned.

## 3. PES6 mail

Before the client was read, the only known answer to `0x4780` was `0x4781`
status 0 and `0x4783` status 0, which the client does not route. Mail is now
served on the client's own ids; see `docs/pes5-pes6-parity.md`, "Mail, read
from the client". `0x3080`/`0x3082`/`0x3084`/`0x3086` on the network-menu
service is a friends list, not mail.

## 4. The `0x4384` points table (PES6)

Sent to the requester only, in answer to `0x4383` (back to the match menu
after a match). 112 bytes. Confirmed from the client since (`0xb6dd00`).

| Offset | Size | Type | Meaning |
|-|-|-|-|
| 0 | 4 | status | 0 |
| 4 + 22·i | 4 | i32 | profile id of participant i (i = 0..3) |
| 8 + 22·i | 2 | u16 | points added by this match |
| 10 + 22·i | 4 | i32 | points total after the match |
| 14 + 22·i | 8 | | four unnamed u16 fields |
| 22 + 22·i | 2 | u16 | rating after the match |
| 24 + 22·i | 2 | u16 | rating before the match |
| 92 | 4 | i32 | group 1 id |
| 96 | 2 | u16 | group 1 points added |
| 98 | 4 | i32 | group 1 points total |
| 102 | 4 | i32 | group 2 id |
| 106 | 2 | u16 | group 2 points added |
| 108 | 4 | i32 | group 2 points total |

Unused participant entries are 22 zero bytes. The table can also go out with
every number zero.

The rules behind the numbers are choices, not protocol facts. Two in use:

- Points recomputed from win rate and games played on a curve from about 120
  to 1000; division 0 to 4 by points thresholds 250, 450, 600, 750; the rating
  field stays 0.
- Points `+ 5 + 7 × goals scored` per match; rating an Elo-like update (base
  20, minimum 2, losing multiplier 0.9, 30% of the gap, capped at a 200-point
  gap), one-on-one only, skipped in friendly lobbies; division 0 to 4 by
  fifths of the ranking ordered by rating then points, 4 highest.

Division runs 0 to 4 in both. The rating in the lobby player record
(`0x4212`/`0x4220`/`0x4222`, offset 114) is either 0 or the real rating.

## 5. PES5

### 5.1 Profile list `0x3012`

Answer to `0x3010`. Always three records, one per slot, an empty slot being
its index followed by zeros. 4 + 3 × 32 = 100 bytes.

| Offset in record | Size | Type | Meaning |
|-|-|-|-|
| 0 | 1 | u8 | slot index 0..2 |
| 1 | 4 | i32 | profile id |
| 5 | 16 | string | name |
| 21 | 4 | i32 | play time, seconds |
| 25 | 1 | u8 | division |
| 26 | 4 | i32 | points |
| 30 | 2 | u16 | games played |

The body opens with a four-byte status. PES6's record is the same with a
48-byte name and a u16 rating inserted before games: 66 bytes.

### 5.2 Lobby profile confirmation `0x4101` and `0x4100`

`0x4100` request: byte 0 is the profile slot; bytes 1 and 2 are inferred to be
platform or language and unknown.

`0x4100` is answered with `0x4101` then `0x4103`. PES5's `0x4101` is 41 bytes:
status (4), profile id (4), then the 33-byte constant `PROFILE_SELECT_TAIL`.

### 5.3 Profile detail `0x4103`

Answer to `0x4102` (profile id, 4 bytes) and the second reply to `0x4100`.
Status (4) then a 57-byte record; an unknown profile gets `0x4103` with an
empty body.

| Offset in record | Size | Type | Meaning |
|-|-|-|-|
| 0 | 4 | i32 | profile id |
| 4 | 16 | string | name |
| 20 | 1 | u8 | division |
| 21 | 4 | i32 | points |
| 25 | 2 | u16 | games (wins + losses + draws) |
| 27 | 2 | u16 | wins |
| 29 | 2 | u16 | losses |
| 31 | 2 | u16 | draws |
| 33 | 2 | u16 | current win streak |
| 35 | 2 | u16 | best win streak |
| 37 | 2 | u16 | disconnects |
| 39 | 2 | | zero |
| 41 | 2 | u16 | goals scored |
| 43 | 2 | | zero |
| 45 | 2 | u16 | goals conceded |
| 47 | 2 | u16 | favourite team (set by `0x4110`) |
| 49 | 4 | i32 | favourite player (set by `0x4114`) |
| 53 | 4 | i32 | rank |

The same 57-byte record, the challenger's, opens the challenge notice `0x4322`:
record, zeros to offset `0x57`, the ping byte from the challenge request, two
zero bytes.

### 5.4 Chat scopes

Request `0x4400`, the same layout as PES6: scope (2), four bytes copied into
the reply, target profile id (4, private only), text from offset 10.

| Scope | Meaning | Delivered to |
|-|-|-|
| `00 01` | lobby | everyone in the lobby, and kept in lobby history |
| `01 02` | room | everyone in the room |
| `00 02` | private | the target, and echoed to the sender |

Any other scope is dropped with no reply. The `0x4402` reply carries only the
**first** scope byte (so 0 for lobby and private, 1 for room), then request
bytes 2..6, sender id (4), sender name (string 16), text up to 126 bytes and
two NULs.

### 5.5 Lobby select `0x4202` counts from zero

Byte 0 indexes the lobby list the client was sent, from zero. Bytes 1..17
address 1, 17..19 port 1, 19..35 address 2, 35..37 port 2, 37..39 an unnamed
u16. Reply `0x4203` status 0, then `0x4220` with the player record to everyone
in the lobby including the arriving player, then lobby chat history about
three seconds later.

### 5.6 Room create `0x4310`

| Offset | Size | Meaning |
|-|-|-|
| 0 | 32 | room name, read up to the first NUL |
| 32 | 1 | not read |
| 33 | 1 | password flag, `1` means a password follows |
| 34 | 16 | password |

A name the lobby already has can be refused with `0x4311` body `ff ff ff 10`.
Success: `0x4306` room record to the lobby, `0x4222` player record (now with
the room id) to the lobby, `0x4311` status 0 to the creator.

### 5.7 Login digest

One `0x3003` handler serves PES5 and PES6. It takes the raw (still encrypted)
payload bytes 32..48 as a bearer token.

Observed, 2026-09-29: a real PES6 client's `0x3003` decrypts to its CD key
(NUL-padded to 32), then `MD5(CD key NUL-padded to 36 ‖ the password as
typed)`, then `01 00` and "1.00". The client has no username field, so a
stored digest that includes a username only matches a player who typed it as
the password. This server stores the ciphertext of `MD5(key ‖ game password)`.

The roster hash is read from the **decrypted** payload: bytes 48..64 on PES5,
58..74 on PES6; on PES6 bytes 0..20 are the serial and 48..58 unknown.

`0x3004` codes: `ff ff ff 10` unknown user, `ff ff ff 11` already logged in,
`ff ff ff 12` roster hash check failed.

### 5.8 Groups, friend mutations and `0x6020`

Inferred PES5 request set: `0x3001 0x3003 0x3010 0x3020 0x3030 0x3040 0x3050
0x3060 0x3070 0x3087 0x3088 0x3089 0x308a 0x3090 0x3100 0x3120 0x0003` (login
service), `0x4100 0x4102 0x4200 0x4202 0x4210 0x4300 0x3080 0x4580 0x4110
0x4114 0x4600 0x4780 0x4a00` (network menu), and `0x4310 0x432a 0x4364 0x4366
0x4368 0x4370 0x4400 0x4b00 0x4320 0x4323 0x4325 0x4350 0x4360` (main). The
client's own table (`corpus/pes5/reference/message-table.txt`, READ) has more.

Anything else answers request id plus one, four zero bytes. The friends list
`0x4580` answers `0x4581` and `0x4583`, status 0 each, nothing between.

### 5.9 Other PES5 facts

- **Match history `0x3070` is not PES6's run.** Request: profile id (4).
  Reply: one `0x3072` packet, status 0, then up to ten 46-byte records, oldest
  first: a byte sent as 0, date string 19 (`YYYY/MM/DD HH:MM:SS`), opponent
  name string 16, opponent id i32, own score u8, opponent score u8, own team
  u16, opponent team u16.
- **Room list entry `0x4302` is constant length.** The 39-byte room header,
  then each player's id (4 bytes), then zeros to fill 48 bytes: 87 bytes
  whatever the occupancy.
- **Room record `0x4306`**: the slot region is padded with `48 - 11n`
  (constant 87 bytes), or with `48 - 4n` in the challenge flow. The per-slot
  team field is each player's own team, always 0 on PES5. The creation record
  writes the id then seven zeros.
- **Player record** (`0x4212`, `0x4220`, `0x4222`, 31 bytes): id (4), name
  (16), in-room flag (1), room id (4), an i32 (always 0), two zero bytes.
  `0x4212` carries the room id when the player is seated.
- **Room exit `0x432a`**: owner gets `0x4331` (leaver name string 16, room name
  string 32) if anyone remains; lobby gets `0x4306` and `0x4222`; leaver gets
  `0x432b` status 0; lobby gets `0x4305` (room id, 4) if the room emptied.
- **Match time `0x4364`**: one byte in fifths; reply `0x4365` status 0, and
  `0x4306` to the lobby.
- **Match exit `0x4370`**: byte 0 side (0 home), byte 1 exit type; reply
  `0x4371` status 0.
- **Lobby type codes** (`0x4201` byte 0 of each entry): `0x5f` open, `0x20`
  no statistics recorded, or a bitmask of allowed divisions (bit 0 through bit
  4).

## 6. PES6 lobby select counts from zero

Byte 0 of `0x4202` is a zero-based index into the lobby list sent in `0x4201`.
Byte layout as in 5.5.

Reply order varies: `0x4203` status 0 and `0x4220` to the whole lobby
including the arriving player; or `0x4203` then `0x4220` to the arriving
player only. A full lobby (100 players) or a region refusal can draw `0x4203`
with the five bytes `ff ff fe 09 01`.

## 7. Other PES6 facts

**Room record `0x4306`/`0x4302`** (131 bytes): byte 4 is the room phase; byte
5 is the value last reported on `0x4377`. Up to six room records can share one
`0x4302` packet, or one per packet.

Room phases:

| Value | Phase |
|-|-|
| 1 | idle |
| 2 | side selection |
| 3 | match settings |
| 4 | team selection |
| 5 | kit selection |
| 6 | formation |
| 7 | match started |
| 8 | match finished |
| 10 | series ended |

**Phase advance `0x4344`**, one byte, the new phase, to every room occupant.
After `0x4360` the room goes to phase 2; each `0x436f` with byte 1 during
phases 2 to 6 counts a participant ready, and when every participant is ready
the phase increments and `0x4344` goes out.

**Ready `0x436f`**: byte 0 is 0, 1, 3 (play again, different teams) or 4 (play
again, same teams). Reply `0x4370` status 0 to the sender. `0x4371` to the
other occupants is profile id (4) plus **the request byte unchanged**.

**Participation `0x4363`**: reply `0x4364` is status (4), the requested byte,
then the player's **participation slot** (0..3, or `ff` when not
participating). `0x4365` to the room is four 6-byte entries: profile id (4),
the player's position in the room (1), participation slot or `ff` (1),
covering **every occupant**, participating or not; empty entries are `00 00 00
00 00 ff` (or position = index).

**Spectate `0x4366`**: one request byte (1). Reply `0x4367`: four zero bytes,
or four zero bytes plus the request byte. Participation is not changed.

**Side assignment `0x4369`**: reply `0x436a` status 0 to the sender, then
`0x436b` to every occupant including the sender: one byte (0, or 1 in group
matches), then the request body. In each 8-byte slot, byte 4 is the side and
byte 7 is 1 for a team leader.

**Game settings `0x436c`**: reply `0x436d` status 0 to the sender, then
`0x436e` with the request body to every occupant including the sender. The
body bytes: match time, time limit, pauses, chat during play, condition,
injuries, substitutions, extra time, penalties, time of day, season, weather.

**Room join `0x4320`**: room id (4), password from offset 4. Reply `0x4321`,
three shapes in use:

| Success body | Failures |
|-|-|
| status 0 (and one more byte, the stored match time, once `0x436c` has been received) | `00 00 00 01` no such room, `ff ff fd da` wrong password |
| status 0 then the joiner's position in the room (5 bytes) | `ff ff fe 09 01` full, `ff ff fd da 00` wrong password |
| status 0 then position (5 bytes) | `ff ff fe 09` full, `ff ff fd da` wrong password, `ff ff ff ff` other, each plus a position byte |

**Room create `0x4310`**: name string 64, flag at 64, password at 65 (17 bytes
after the name). Reply `0x4311`, status 0. A duplicate name is either refused
with `ff ff ff 10` or accepted. The creator can get `0x4306`, `0x4222`,
`0x4311`, then a peer record run `0x4346`/`0x4347`/`0x4348`.

**Room exit `0x432a`**: `0x432b` status 0 to the leaver; `0x4306` and `0x4222`
to the lobby; `0x4305` (room id) to the lobby when it empties. Also possible:
`0x4365` to the lobby, `0x434c` (new owner's profile id, 4) to the room, and
`0x4331` (four zero bytes, then the leaver's profile id, then a zero byte).

**Lobby presence**: `0x4220` player record on arrival (section 6); `0x4221`
profile id (4) to the lobby on leaving; `0x4222` player record to the lobby
whenever a player's room changes, carrying the room id at offset 106 (or `ff
ff ff ff` there in `0x4220`/`0x4222` and the real room id in `0x4212`).

**Chat `0x4400`** (PES6). Scopes `00 01` lobby, `00 02` private, `01 08` room,
`01 05` match, `01 07` stadium, each delivered to its audience with the scope
and request bytes 2..6 echoed. Another reading: byte 0 is place (0 lobby, 1
room) and byte 1 channel: 1 lobby, 2 or 3 private, 4 group, 5 match, 7
stadium, 8 room, 9 own team, with `ff ff ff ff` echoed at 2..6.

**Peer record `0x4347`**: bytes 72..74, which this server writes as a zero u16,
are either zero or the occupant's room position twice. The 32-byte lead is
either zeros or the constant run that follows the profile id in `0x4101`.

**`0x4101`**: 41 bytes, or 96 bytes: status, profile id, a 37-byte run, the
group name (string 48), three trailing bytes. Read from the client since: 96
(STATUS.md superset item 3).

**Other variations**: `0x3002` (16 zero bytes or a 16-byte constant), `0x3052`
(71 zero bytes or 75 bytes with a date string; the client reads 75 with the
date at 26, READ), `0x3062` (one zero byte or 14 bytes), `0x4200` byte 0 (game
version or language). Lobby type codes: `0x1f` menu, `0x5f` PC, `0x3f`
friendly (no points), `0x9f` PS2.

**Block list replies**: `0x4520` succeeds on `0x4521` and fails on `0x4522`
with `ff ff ff ff`; `0x4522` succeeds on `0x4523` and fails on `0x4524` (the
client does not route these as replies).

**Profile detail `0x4103`** (PES6, 418-byte record after the status): record
offsets 394..408 are competition gold and silver medals, an unknown u16,
winners' cup gold and silver medals, an unknown u16, an unknown byte (406) and
the language byte (407), or the language as a u16 at 406.

## 8. Discrepancies with this server, 2026-09-29

The tests for the fixes are in
`crates/pes-era-fixedbinary/tests/reference_facts.rs`. Fixed:

1. PES6 lobby select took byte 0 as a World lobby id, refusing the first
   lobby.
2. Room exit `0x432a` got no `0x432b`, and an emptied room no `0x4305`.
3. PES6 sent no `0x4220` on lobby arrival, no `0x4221` on departure and no
   `0x4222` on a room change.
4. `0x4364`'s second byte was a boolean, not the participation slot or `ff`.
5. No phase advance `0x4344` on PES6.
6. `0x4383` got no `0x4384`.
7. No `0x436a` / `0x436d` acknowledgements before the `0x436b` / `0x436e`
   broadcasts.
8. Spectate `0x4366` was answered on `0x4364` and removed the player from
   participation.
9. `0x4371` carried a boolean instead of the request byte.
10. `0x4365` listed participants only, all at position 0.
11. PES6 chat ignored the scope.
14. PES5 `0x3070` was answered with PES6's `0x3071`/`0x3073` run.
15. PES5 `0x4302` room list entries were not padded to 87 bytes.
16. PES5 `0x3012`, `0x4101` and `0x4103` were not rendered.
17. PES5 `0x4322` carried zeros where the challenger's record goes.
18. PES5 `0x4306` slots all carried the home team.
19. PES5 `0x4212` never carried a room id.
20. A comment on `0x4306` padding.
21. A duplicate room name is refused on PES5 (`unique_room_names`).
22. The description of `0x4103` offsets 394..408.

Also fixed in the same pass: the room record `0x4306` reaching the creator and
the room's occupants, and PES5's `0x4331` to a room's owner when somebody
leaves.

Left: 12 (`0x4321` with a fifth byte, the joiner's room position), 13 (block
failures on `0x4522`/`0x4524`), 21 for PES6, PES6 chat scopes other than
lobby, room, match, stadium and private, and the room id in a PES6 `0x4222`
after a player leaves a room (written as zero; the room just left and `ff ff
ff ff` are the alternatives).

PES 2009 delegates to the PES6 profile, so items 2 to 11 apply to it as well
(`crates/pes-era-fixedbinary/src/profile_pes2009.rs`); for that title this is
PES6's evidence carried over, not a PES 2009 fact.
