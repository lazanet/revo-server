# PES 2012: the plain room list and the lobby member list

Symptom (OBSERVED 2026-10-21, two retail clients in Lobby 1 of the Open
Community): one client created a password room, the server pushed
`CMD_REQWATCHL_ROOMLIST` ADD with a complete record, and the other client's
Match Room List showed "Room Numbers 0". The owner's own Match Room Details
were blank (Password OFF, Participating Users 0/0). Community Match rooms,
sent as `CMD_REQWATCHL_COMMU_ROOMLIST` with the same record builder, listed
fine on 2026-10-19.

## Cause (READ, addresses in the dump)

The two room-list commands go through one room reader, `0x540fe0` (list) and
`0x540400` (one room), but are called with a different third argument:

- `CMD_REQWATCHL_COMMU_ROOMLIST` (`0x6023e0`, `0x6b9ba0`, `0x6c10a0`): 1.
- `CMD_REQWATCHL_ROOMLIST` (`0x57f730`, filter 6 = every `match_type`): 0.

That argument reaches `0x53bbf0`, run once per `gamer` entry. When it is 1 the
entry is stored from the record. When it is 0 the entry is stored from the
client's own lobby member store (`DAT_017187d4`, looked up by `pid` with
`0x52d090`) and `0x53bbf0` returns 0 if the pid is not in that store, which
drops the whole room. For this command the `gamer` entry needs only `pid`,
`is_room_owner`, `side`, `is_watcher`, `enter_no`, `game_no`, `mpid` and
`guest_mpid` (the shorter key set in `0x53d650`); `name` is not read from it.
That is why `gamer.name` being empty did not matter.

The member store is filled by `0x544b40` from `CMD_REQWATCHL_BLOCKPLAYERLIST`.
PES 2012's reader requires, per `blockplayer_list[i]` entry (the slot reader
`0xd3a680`, missing-key branch `0xd3a7ac`): `pid` (5), `name`, `division`,
`room_id` (4), `rating` (4), `kind`, `lang`, `npid`, `xuid` (6),
`is_restricted`, `position_want`, `player_name`, `selfreport_level`,
`gameplayer_id` (5). The server sent PES 2013's shape, which lacks
`division`, `position_want`, `player_name`, `selfreport_level` and
`gameplayer_id`. INFERRED from the reader: every entry failed to parse, the
store stayed empty, and every room of the plain list was dropped.

Also READ: `selfreport_level` is looked up in table `0x48`
(`BEGINNER AMA PRO LEG STAR`), and PES 2013's `AMATEUR` (Yara's level in the
log) is not in it. `division` is table `0x19` (`D5 D4 D3 D2 D1 NONE`).

The room record's own keys (`0x540400`) and the gamer, gameenv, team, team_flag
and score readers were checked against the logged record and nothing in it is
missing or outside its enum table. The `match_type` filter in `0x540400`
(`param_2 == 6 || match_type == param_2`) does not apply to the plain list
(filter 6); the Community screens pass 3 (`COMMU`), 2 (`LEGENDS`) or 5
(`COMMU_VERSUS`).

## Fix

`pes2013_lists::pes2012_block_players` adds the five keys to each member
entry, for PES 2012 only (`bridge.rs`). CHOSEN: `player_name` equals `name`;
`division` is the player's own; `position_want` is `CF`; `gameplayer_id` is 0;
`selfreport_level` maps PES 2013's six levels onto the client's five
(`AMATEUR` to `AMA`, `STANDARD` and `PROFESSIONAL` to `PRO`, `TOPPLAYER` to
`LEG`, `SUPERSTAR` to `STAR`). `pes2012_rooms` also puts the player's name in
`gamer.name` from the lobby user list, since the Community variant reads it.

Tests: `crates/pes-era-keyvalue/tests/pes2012_lobby_rooms.rs`.

## Not changed

- The room's `gameenv` still echoes the default (`10MINUTES`, extra time off)
  rather than the owner's `CMD_SET_GAMEENV`; the World holds no per-room
  settings yet. The shortest match time the client offers is `5MINUTES`
  (table `0x1e`, after `NOSET`); it is picked in the client's room settings,
  not by the server.
- PES 2011 (reader `0xc7ae50`) was not read for its member list; its own
  references decide whether it needs the same keys.

## Retail check

Two clients in the same lobby, one creates a room, the other opens Match Room
List: it should show "Room Numbers 1" with the room. If it still shows 0, the
missing-key breakpoint at `0xd3a7ac` (gdb RAW, print the two key names at
`$edi-0xc` and `$edi-0x8`) on the lobby login names the key still absent.
