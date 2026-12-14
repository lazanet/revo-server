# PES 2012: friends, mail and the Personal Data Manager

Facts are marked OBSERVED (seen on a retail client on 2026-10-22, in this server's logs and in
screenshots), READ (read in the client's code: addresses are in a `dump_image` of `pes2012.exe`,
image base 0x400000, decompiled with the project's Ghidra pipeline), INFERRED (follows from READ
facts, no run confirmed it) or CHOSEN (a value this project picked because nothing establishes
Konami's own). PES 2011 is at the end.

## Where the player finds them

OBSERVED. The social screens are not on the online top menu and not in the lobby. They sit under

    Online > Options (the gear tile, second from the right) > Personal Data Manager

The Options tile opens a two-row menu, "Online Settings" and "Personal Data Manager". "Online
Settings" is Quick Match Settings, Edit Demo Scene Chat, Controller Settings and Camera Settings
and has nothing social. "Personal Data Manager" opens scene `0x62` and then the hub `0x621`
, seven rows:

| row | scene | what it is |
|---|---|---|
| User Details | `0x622` | the player's own profile pages |
| Edit Basic Info | `0x623` | home community and comment |
| User Search | `0x628`, form `0x6281`, results `0x6282` | find a player by name, Partial Match or exact |
| Messages | `0x627`, menu `0x6271` | Inbox, Outbox, Compose message |
| Community Card List | `0x62a` | the player's communities |
| Friends List Manager | `0x625`, lists `0x6252` and `0x6253` | Friend, and Requests sent and received |
| Black List Manager | `0x626` | the black list, with Remove from Black List |

READ for the row to scene mapping: the hub's selection function `0x58b260` returns, for tile values 0
to 6, `0x622 0x623 0x628 0x627 0x62a 0x625 0x626`. An earlier version of this document took tile 4
for the black list pages; the run shows tile 4 is the community cards and the black list is tile 6.
OBSERVED for the ids: a breakpoint on the scene factory (`0x546180`, the id is its first argument)
printed `0x62` and `0x621` when Personal Data Manager was confirmed, then `0x628`, `0x6281`,
`0x6282` for User Search, `0x627`, `0x6271`, `0x6272`, `0x6273`, `0x6274` for the message screens.

The other menus' ids, OBSERVED the same way: `0x156` and `0x1561` the online top menu, `0x157`,
`0x1573`, `0x15731` Match Lobby (the server list), `0x15735` the lobby User List, `0x158`
Competition, `0x159` Community, `0x15a` Legends, `0x15b` Master League Online. The Information
tile is a news list (the Konami Online User Agreement).

## Add Friend

OBSERVED. A friend request is sent from the User Search results, not from the lobby:

1. User Search > User name (text entry, `Yara`) > Search. The client sends `CMD_SEARCH_PLAYER`
   with `option="PART"` and `pname`. Confirming a result row opens a pop-up with User Details,
   Add friend and Black List.
2. Add friend > "Send a Friend Request to Yara?" > Yes sends `CMD_SEND_FRIENDREQ` (`to_pid`,
   `mes_body`) and shows "Friend Request sent." Scene `0x645`.
3. The pop-up on a search result for a player who is already a friend has User Details and Black
   List only. The lobby User List (`0x15735`) pop-up has
   User Details and Black List for a player who is not a friend either, so Add Friend cannot be
   sent from the lobby.

READ for why: the pop-up widget is built by `0x51dfd0(a, b, kind, flag)` from each list scene's
pop-up factory (virtual slot 42: `0x5742b0` for the lobby list, `0x57fd40` and `0x5a36a0` for the
others). The lobby list passes kind 1 and a flag that is true only when the session's online
area is 2 (`0x1718748+0x14`, derived from a stack of area ids by `0x51f1a0`: 1 to 3 is area 1,
4 to 6 is 2, 7 to 12 is 3, 13 and up is 4). The run saw area 1 and no Add Friend. The search
lists pass kind 0, whose item is Add friend. INFERRED: an area-2 lobby list would add it; no
area-2 list was found.

The receiving player, OBSERVED: Friends List Manager > Requests sent and received shows the
request ("Request Friend Add", user name, "Online Status: Logged In"). Confirming it opens User
Details, Accept Friend Request and Decline Friend Request. Accept > Yes sends
`CMD_REPLY_FRIENDREQ` (`from_pid`, `answer` as enum 0x5a, `YES` or `NO`; READ at `0x621500`) and
shows "Accepted Friend Request." The Friend list then shows both players with their online
status. Decline and Delete use `CMD_DEL_FRIENDREQ` (`to_pid`) and `CMD_DEL_FRIEND` (`from_pid`),
READ at `0x621290` and `0x621780`; not driven.

Adding a player to the black list ends the friendship (OBSERVED: Reply on a mail from the blocked
friend then says "To write messages, you must add a Friend to your Friend List.").

## Mail

OBSERVED. Messages > Compose message first shows the Friends List (a Select / User Details
pop-up), so mail can be written only to a friend. Select opens the form (To, Title 0/40, Body
0/320, Send). Send > "Send Message?" > Yes sends `CMD_SEND_SHORTMAIL` (`to_pid`, `to_npid` 0,
`mes_subject`, `mes_body`; READ at `0x60c4e0`), which needs only `result`. The sender's Outbox
shows the title, the recipient and the date; opening it shows the body with Reply greyed and
Delete. The recipient's Inbox shows the same; opening it flips the row to read, shows the body,
Reply and Delete. Delete > Yes sends `CMD_DEL_SHORTMAIL` and the inbox is "No Messages." again.
An empty folder is a "No Messages." dialog, not an empty list.

Reply shapes READ from the client:

| command | reply fields the client reads |
|---|---|
| `CMD_GET_SHORTMAILLIST` (`0x61f2c0`) | `smail_num`, then `smlist[i]`: `smail_id`, `from_pid`, `from_name`, `mail_type` (enum 0x27, `MAIL_NORMAL` first), `reply_enable` (enum 0x5a), `read_flag` (enum 0x5a), `date`, `mes_subject` |
| `CMD_GET_SENDSHORTMAILLIST` (`0x61e030`) | `smail_num`, then `smlist[i]`: `smail_id`, `to_pid`, `to_name`, `date`, `mes_subject` |
| `CMD_GET_SHORTMAIL` (`0x611350`) | top level: `from_pid`, `from_name`, `mail_type`, `reply_enable`, `date`, `mes_subject`, `mes_body` |
| `CMD_GET_SENDSHORTMAIL` (`0x610a90`) | top level: `to_pid`, `to_name`, `date`, `mes_subject`, `mes_body` |
| `CMD_SEND_SHORTMAIL`, `CMD_DEL_SHORTMAIL`, `CMD_DEL_SENDSHORTMAIL` | `result` only |

`date` is read as a signed 32-bit number and shown as `22/10/2026 04:47` (OBSERVED), so epoch
seconds are right. The request side: `CMD_GET_SHORTMAILLIST` and `CMD_GET_SENDSHORTMAILLIST`
carry no field, the single-mail and delete commands carry `smail_id`.

Before this change the inbox rows had no `mail_type`, `reply_enable` or `read_flag`, so Reply
would have been disabled and every mail shown unread. The server now sends all three:
`reply_enable` is `YES` and `mail_type` is `MAIL_NORMAL` (CHOSEN: every mail comes from a
player), and `read_flag` follows the World's read state (OBSERVED: the row changed after the mail
was opened).

## Friend list, black list and search replies

`CMD_GET_FRIENDLIST` (request `target_pid`). READ (`0x5da6d0..0x5dbbe0`): `friend_num`, then
`flist[i]`: `name`, `pid`, `state` (enum 0x1b, `Friend SentReq RecievedReq`), `rating`,
`division` (enum 0x19), `is_login`, `is_ingame` (enum 0x5a), `lobby_name`, `block_name`,
`room_name`, `room_id`, `xuid`, `mode` (enum 0x3e), `is_restricted`, and `server` (enum 0x55,
`GATE ACCOUNT MENU VDPCHAT`, which has no lobby value, so it is not sent). `is_login=YES` shows
"Logged In" in the Online Status column (OBSERVED). A row whose `state` is outside the enum is
skipped.

`CMD_GET_BLACKLIST` (reply parser `0x5304c0`, read 2026-10-20): `list_num`, then `blist[i]`:
`pid`, `name`, and optionally `rating`, `division`, `is_restricted`. `CMD_ADD_BLACKLIST`
(`target_pid`, `target_npid`) and `CMD_DEL_BLACKLIST` (`target_pid`) are answered with `result`
(OBSERVED: "Added to Black List." and "Removed from the Black List.").

`CMD_SEARCH_PLAYER` (reply read at `0x61c5d0..0x61db40`): `count`, then `list[i]`: `pid`, `xuid`,
`name`, `lobby_name`, `svrtype` (enum 0x55), `block_name`, `room_name`, `rating`, `division`
(enum 0x19), `mode` (enum 0x3e), `is_restricted`, `inmatch` (enum 0x5a), `block_id`. There is no
`manner` and no `room_id`. Before this change the server sent `count` and no `list`, on the
belief that the client never reads `list`, and the result screen showed one row with an empty
name; that is how the error was found. After the fix the row reads "Yara" (OBSERVED).

## Edit Basic Info

OBSERVED. Leaving Edit Basic Info sends `CMD_SET_HOME_COMMU` (`commu_id`, 0 when nothing is
chosen; send sites `0x5543bf` and `0x6426a4`). The server refused it, and the client showed "An
error has occurred." over the same screen, which could not be left. The server now answers with
`result` only and keeps nothing (the World has no home community: a named seam). The screen then
returns to the hub (OBSERVED).

## Login-time loader

READ. `0x53b0d0` runs at login: it sends `CMD_WATCH_FRIENDLIST` and `CMD_WATCH_FRIENDREQ`, then
`CMD_GET_BLACKLIST`, then `CMD_GET_FRIENDLIST`, and stores both lists in the session object. That
stored list is what hides Add friend for a friend and what allows Reply. The account block parser
at `0x53ed70` reads `mailcount` and `newmail` for the mail indicator.

## Not driven

- Decline Friend Request, Delete friend, Delete sent mail, Reply with the form pre-filled.
- A friend row with a location (`lobby_name`, `block_name`, `room_name`): the rows are built, the
  screen was seen with the friend outside a lobby only (Details "-").
- The new-mail indicator on the online menu, mail to an offline friend, Community Card List.

## Method notes

Scene ids: break at `0x546180` with `printf "%x", *(int*)($esp+4)`. A scene can be entered without
its menu by `set *(int*)($esp+4)=0x621` at the same breakpoint when some harmless tile's id
passes; that confirmed the hub before the Options path was found. The menu text is in the layout
data and could not be read from code; the screens name every row.

## PES 2011

Same screens, driven on two retail clients (OBSERVED 2026-10-22, Aldo and Bruno).

Path: login through Online > Quick Match (the account dialog), then in the Quick Match Menu the
Options tile (third) > Personal Data Manager.
The hub has six rows: User Details, Edit Basic Info, User Search, Messages, Friends List Manager,
Black List Manager. There is no Community Card List row. Online > Master League Online and the
other Online entries are different logins and have no such tile.

OBSERVED on PES 2011: User Search finds Bruno (`CMD_SEARCH_PLAYER`, the row shows the name),
the result pop-up has User Details, Add friend, Black List, "Send a Friend Request to Bruno?" >
Yes shows "Friend Request sent."; on the other client Friends List Manager > Request Friend Add
lists Aldo as "Logged In", Accept Friend Request > Yes shows "Accepted Friend Request."; the
friends list then shows the friend, Compose message shows the Friends List first, the form
(To, Title, Body, Send) sends `CMD_SEND_SHORTMAIL`, the Outbox shows the title, recipient and
date, and the other client's Inbox shows it with the body and Reply enabled
.

READ: the same keys are in `pes2011.exe` (not packed): `smlist[`, `smail_num`, `from_pid`,
`from_name`, `mail_type` (enum 0x23), `reply_enable` and `read_flag` (enum 0x4c), `friend_num`,
`is_login`, `is_ingame`, `lobby_name`, `block_name`, `room_name`, `xuid`, and for search
`inmatch` and `block_id`. `is_restricted` is not in PES 2011's image, so it is not sent there.
The send sites are in `corpus/pes2011/reference/message-table.txt`. The server shares
`pes2011_render` for both titles (`crates/pes-era-keyvalue/src/pes2013_social.rs`), with
`is_restricted` for PES 2012 only. PES 2011 did not send `CMD_SET_HOME_COMMU` when Edit Basic Info
was left unchanged (OBSERVED); the answer exists for it anyway.

Not driven on PES 2011: black list, Decline, Delete, mail delete, Reply form.
