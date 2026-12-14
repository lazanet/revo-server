# PES 2021 follow: where the client sends CMD_FOLLOW_USER, CMD_GET_FOLLOW_LIST and CMD_LOCK_FOLLOW_USER

Question: which screen and which button sends the three follow commands, and
where the follow list is shown. Answer: follow is a Co-op feature. It is not
in the Friendly Match Lobby user list or in the post-match "Changes in rating"
screen, which is why neither showed it.

Grading. **READ** means read from `PES2021.exe` (PE32+, image base
`0x140000000`; the `.text` of the file on disk is usable, see
`docs/pes2021-matching-sequence.md`) with the Ghidra project and RTTI. **INFERRED**
means it follows from READ facts with one link not traced. **NOT READ** means
the text shown on the button, which lives in the language data and was not
extracted. The follow flows were driven on two retail clients and are **OBSERVED**
(`docs/coverage.md`, the Follows rows): the Following List screen on 2026-10-21
(Lock, Unlock, Remove) and the Follow Setting flow after a co-op match on
2026-10-22. The findings below are the reading that preceded those runs.

## Result

Menu path to drive (PES 2021, and PES 2019 / PES 2020 by the same code):

1. Follow List (sends `CMD_GET_FOLLOW_LIST`, then `CMD_LOCK_FOLLOW_USER` and
   the unfollow half of `CMD_FOLLOW_USER` from a row's popup):
   Online > Online Co-op (the Co-op main menu, entries Casual Match, Clan
   Match, Stats, Settings) > Co-op Settings > Follow List (6th of 7 entries:
   Clan Edit, Joined Clans, Search Clan, Pending List, Request List,
   **Follow List**, Reject List). Select a row to get the popup.
2. Follow (the follow half of `CMD_FOLLOW_USER`): a flow that runs at the end
   of a Co-op match and lists the other human members of your Co-op group,
   on the "Follow Setting" scene. INFERRED trigger; to see it, finish a Co-op
   match (Casual Match, Clan Match or myClub Co-op) and stay for the screens
   after the result.

There is no follow button on the Friendly Match lobby User List >
User Information page, or on the post-match rating screen. Both are the
generic user list (`MenuOnlineUserList`), and nothing in the follow classes
refers to them (READ: the only creators of the three tasks are listed below).

## Command senders (READ)

Each command is one `onlinemode` task class. Every creator of each class
(searched for the vtable address by `lea`) is listed, so there are no other
senders in the executable.

| Command | Task class, vtable | Creators |
|---|---|---|
| `CMD_FOLLOW_USER` | `onlinemode::FollowUser`, `0x142775608` | `0x140d753e0` (state 5 of the follow flow `0x140d754f0`), `0x140e10ce0` (the Follow List popup, via `0x140e10db0`) |
| `CMD_GET_FOLLOW_LIST` | `onlinemode::GetFollowList`, `0x1427b0f08` | `0x140e10840` (the Follow List menu, states of `0x140e10160` and `0x140e104e0`), `0x14139c4b0` (process `OnlineCoopFollowList`) |
| `CMD_LOCK_FOLLOW_USER` | `onlinemode::LockFollowUser`, `0x1427b0f50` | `0x140e106b0` only (popup actions 5 and 6 of `0x140d7d7a0`) |

Command-object code (request encoders and result decoders) is in
`social-decoders.txt`: encoders
`0x141e0a1b0` (follow), `0x141e0e110` (lock), decoders `0x141e0b7c0`,
`0x141e0c9c0`, `0x141e0e830`. The command-name strings are referenced from
`0x141e09d83`, `0x141e0bca9`, `0x141e0dd5e` (READ).

## The Co-op menu chain (READ)

Menus are registered in a static table of 0x28-byte entries
{factory, `Class::CreateObject` name, scene path, 1, 0}; the Co-op
entries run from `0x1434c2118` on. Relevant entries:

| Scene path | Class | Where |
|---|---|---|
| `Online/CoopMatch/CoopMenuMainMenu` | `menu::OnlineCoopMain`, vtable `0x14277ce98` | entry `0x1434c2118` |
| `Online/CoopMatch/CoopMenuCoopSettings` | `menu::OnlineCoopMenuSettings`, vtable `0x14277f950` | entry `0x1434c2168` |
| `Online/CoopMatch/CoopMenuFollowList` | `menu::OnlineCoopUserFollowList`, vtable `0x142777928`, ctor `0x140d7d670`, factory `0x140d7da90` | entry `0x1434c2250` |
| `Online/CoopMatch/CoopMenuFollowListUserInfo` / `...ClanInfo` | `OnlinePlayerInfo`, `OnlineCoopMenuClanInfo` | pages the popup opens |
| `Online/CoopMatch/CoopMenuFollowSetting` | `menu::OnlineCoopUserFlowFollowRequest`, vtable `0x1427753a0`, factory `0x140d75210` | entry `0x1434c2900` |
| `Online/CoopMatch/CoopProcessFollowList`, `...CoopProcessFriendList` | `process::OnlineCoopFollowList`, vtable `0x1428eae58` | entries `0x1434e7138`, `0x1434e7198` |

- Co-op main menu: its button handler `0x140d8b4c0` maps the four buttons to
  the next-scene names `quick_match` (`0x14277caf0`), `clan_match`
  (`0x14277cb00`), `stats` (`0x14277cab4`) and `coop_settings`
  (`0x14277cb10`) (READ).
- Co-op Settings: the item table is at `0x1434cc6b0`, pairs of {text id,
  next-scene name}: `clan_edit` 0x465000e, `joined_clans` 0x465000f,
  `search_clan` 0x4650010, `pending_list` 0x4650011, `request_list`
  0x4650012, **`follow_list` 0x4650013** (name `0x14277f850`,
  table slot `0x1434cc700`), `reject_list` 0x4650014. The enable callback
  `0x140d94450` gates only items 3 and 4 (pending and request lists) on
  flags in the session context; `follow_list` is always enabled (READ).
- The Follow List screen's layout is `cpk_dat/common/menu/mode/followList.bin`
  (string near `0x1427b0750`), and the same menu's header text id is
  `0x4650013` (`0x140d7dec0`). An empty list shows `MenuFollowEmptyDialog`
  (string present; the branch that selects it was not traced).
- Which next-scene name reaches which scene path is data-driven. No code
  references the scene-path strings (searched for `lea` and pointers: only the
  table holds them), and the menu data files were not found in the archives
  searched, so the `follow_list` to `CoopMenuFollowList` link is INFERRED from
  the matching names and text id, not read as a pointer.

## The Follow List popup (READ)

`0x140d7dab0` builds the row popup as a list of action codes and
`0x140d7d7a0` dispatches them:

| Action | Text id | Does |
|---|---|---|
| 0 | 0x1f7002e | open the user's information (next scene `userinfo`, `0x1427b0718`) |
| 3 | 0x4650028 | open the clan information (`claninfo`, `0x1427b0738`) |
| 4 | 0x6c00d5 | `onlinemode::InviteClan` (vtable `0x1427b0ec0`), only when the viewer may invite and the user has no clan |
| 5 or 6 | 0x6c0150 / 0x6c0151 | `LockFollowUser` through `0x140e106b0`; 5 is shown when the lock flag byte (`+0x31` of the user record) is clear, 6 when set. Request fields `pid`, `target_pid`, `is_lock` (social-decoders.txt) |
| 7 | 0x465007c | `0x140e10db0` builds a one-pid record and calls `0x140e10ce0`: `FollowUser` with that pid in `unfollow_user_id_list` |

Which text ids are "Lock", "Unlock" and "Unfollow" is INFERRED from the
dispatch; the strings were not read. The list itself is fetched when the menu
opens (`0x140e10160` state 2 calls `0x140e10840`, which creates
`GetFollowList`); `0x140e10eb0` copies the result into the session context at
`+0xa70` and the rows are drawn from it.

## The follow flow after a Co-op match (READ, trigger INFERRED)

`menu::OnlineCoopUserFlowFollowRequest::Action` is `0x140d754f0`, a state
machine on `+0x90`:

- State 1 walks the own Co-op group's members (`ctx+0x70` is the group
  vector at `ctx+0x58+0x18`, 0x68-byte records, see
  `docs/pes2021-coop-addresses.md`), skipping the player's own pid and guests
  (`+0x30`). A member whose byte `+0x33` is clear goes to the candidate list at
  `ctx+0xa08` unless the filter at `ctx+0xac0` rejects it; the others go to
  the list at `ctx+0xa20`. With both lists empty it goes straight to state 8.
- State 2 opens the part `MenuOnlineCoopUserFollowRequest` (global
  `0x1434cc058`, string `0x142775140`) with the candidate list. State 3 would
  open `MenuOnlineUserList` instead (`0x1434cc060`).
- State 5 (`0x140d753e0`) creates `FollowUser` with the follow list
  `ctx+0xa20` and the unfollow list `ctx+0xa38`. State 6 (`0x140d752f0`)
  creates a second task from `ctx+0xa90`, `ctx+0xaa8`, `ctx+0xac8`, the set and
  unset pid lists of `CMD_SET_COOP_REJECT` (INFERRED from the argument shapes).
- State 8 leaves with `return` or, by the session's mode, `myclub`, `quick`
  or `clan` (strings `0x142774fe4` to `0x142775004`), which are the same three
  Co-op modes the main menu offers. That is why the flow is placed after a
  Co-op match; the parent that starts it was not traced.

## PES 2019 and PES 2020

The same classes and strings exist in both executables (READ by RTTI and string
search), including `follow_list`, `reject_list`, `coop_settings`,
`MenuFollowEmptyDialog` and the three `Online/CoopMatch/...Follow...` scene
paths. Vtables:

| Class | PES 2019 | PES 2020 |
|---|---|---|
| `FollowUser` | `0x1423688b0` | `0x142716ec8` |
| `GetFollowList` | `0x142396ad8` | `0x142752888` |
| `LockFollowUser` | `0x142396b20` | `0x1427528d0` |
| `OnlineCoopUserFollowList` | `0x14236ab08` | `0x142718168` |
| `OnlineCoopUserFlowFollowRequest` | `0x142368648` | `0x142716c60` |

That the Settings item table and popup match PES 2021's was not compared
entry by entry (INFERRED from identical class and string sets).

## What a server needs for this

Nothing beyond what `crates/pes-era-keyvalue/src/pes2021_social.rs` already
answers. To see the screens a Follow List needs at least one follow stored,
or the empty-list dialog appears.
