# PES 2013: friends, requests and mail on retail clients

Two retail PES 2013 clients (accounts "lobby2" and "clientb") against this server,
2026-10-22. OBSERVED means seen on a client's screen
with the server's log beside it. READ means read in the client image (`pes13-online.bin`, a
running-process dump, base 0x400000). INFERRED means a reading with no run behind it.

## Short answer

- Friends work end to end on two clients: Add friend, accept, decline, remove, the friends
  list, a friend's User Details, and the client's own refusal text for a repeat request.
- Mail is not part of this client. It never sends `CMD_SEND_SHORTMAIL`, the inbox, read or
  delete commands, and its one mail screen (the Outbox) is not reachable from any menu a
  PC player has. There is no mail to compose, open, reply to or delete, so nothing was
  left unverified there.
- It has no user search and no black list either (`CMD_SEARCH_PLAYER`, `CMD_ADD_BLACKLIST`,
  `CMD_GET_BLACKLIST` and `CMD_DEL_BLACKLIST` have no sender). "Match Block List" is the
  match-reject list (`CMD_GET_MATCHREJECTLIST`, `CMD_SET_MATCHREJECTPID`).
- The friends list shows names only. The client reads `name`, `pid` and `state` per row and
  nothing about whether the friend is online, so no online status can be shown.

## Menu path

    Main menu > Options > Online Settings > Friends List Manager
        Friend                  the friends list
        Request Friend Add      requests sent to you and by you (state SentReq / RecievedReq)
    Main menu > Options > Online Settings > Match Block List

Add friend is not in a menu. It is on the pop-up of a user in a match room: room > User List
> select the other user > "Add friend" (the entry for your own name offers only User
Details). OBSERVED. The other places a PES 2013 player can find a user (lobby list, ranking
tables) were not tried; an earlier run saw "Add friend" on the ranked result menu too.

## What was observed

| Step | Client text | Server |
|---|---|---|
| Room > User List > clientb > Add friend > Yes | "Send a Friend Request to clientb?" then "Friend Request sent." | `CMD_SEND_FRIENDREQ` NOERR, `CMD_WATCH_FRIENDREQ` push to the other client |
| The other client | an envelope appears in the top bar | |
| Same request again | "You have already sent this user a Friend Request." | `ERR_FRIEND_PERMISSION_WAITING_STATE` |
| Online Settings > Friends List Manager > Request Friend Add | the asker's name; pop-up User Details, Accept Friend Request, Decline Friend Request | `CMD_GET_FRIENDLIST`, the asker with state `RecievedReq` |
| Accept > Yes | "Accepted Friend Request."; the envelope goes away | `CMD_REPLY_FRIENDREQ` `answer=YES` `from_pid`, then `CMD_WATCH_FRIENDLIST` to both |
| Friend | the friend's name on both clients | `flist` with state `Friend` |
| Friend > pop-up > User Details | the profile page | `CMD_GET_PLAYERINFO` |
| Friend > pop-up > Remove Friend | "Remove each other from both Friend Lists. Proceed?" then "Removed from Friend List."; the other client's list is empty on its next open | `CMD_DEL_FRIEND` NOERR, watch pushes |
| Request again, then Decline > Yes | "Declined Friend Request." | `CMD_REPLY_FRIENDREQ` `answer=NO` |
| Match Block List, Request Friend Add with nothing in them | "No Data" | `reject_list_num` 0, `friend_num` 0 |



## READ from the client

The commands the PC client builds (`corpus/pes2013/reference/command-requests.txt`):
`CMD_SEND_FRIENDREQ` (0x648b80; `to_pid`, `mes_body`), `CMD_REPLY_FRIENDREQ` (0x63bbc0;
`answer` through enum 0x64, whose values are `NO` then `YES`, and `from_pid`),
`CMD_DEL_FRIEND` (0x63be40; `from_pid`), `CMD_DEL_FRIENDREQ` (0x63b950; `to_pid`),
`CMD_GET_FRIENDLIST` (0x597620, 0x5c56b0), the two watches (0x5c5780), the two match-reject
commands, and `CMD_GET_SENDSHORTMAILLIST` (0x63a800). The rest of the mail family, the
search and the black list appear only as names in the kind and error tables.

Scenes. The send-friend-request task (vtable 0x14329c0, constructor 0x648a20) is built by
the scene whose factory (0x5fa0b0) is selected by scene id 0x844. The only mail command
the client builds belongs to the task at vtable 0x14316e4 (constructor 0x63a0d0), which the
scene 0x82b31 (constructor 0x5f03b0) creates. That scene sits under 0x82b3, which is tile 1
of the three-tile hub 0x82b1 (tile values 0, 1, 2 go to 0x82b2, 0x82b3 and 0x82b4; selector
0x5f1b70). The hub 0x82b is tile 3 of the six-tile hub 0x82 (selector 0x5fd4c0, jump table
0x5fd524: tiles 0, 1, 2, 3, 4, 5 go to 0x822, 0x825, 0x82c, 0x82b, none, 0x827). It is the
same Personal Data Manager shape PES 2011 and PES 2012 have (`docs/pes2012-friends-mail.md`).
INFERRED: on PC nothing opens group 0x82, so the Outbox, the Konami ID scene 0x826 and the
search are unreachable. No code that returns 0x82 as a next scene was found, and the
Options menu has its own Online Settings in its place; no client run reached it.

## Server

No server change was needed. The 2013 replies the server already sent
(`crates/pes-era-keyvalue/src/pes2013_social.rs`) were taken without an error by every
screen above: `flist` rows with `name`, `pid`, `state` (`Friend`, `SentReq`,
`RecievedReq`), the bare watch pushes, and the `result` refusal for a repeat request.
The mail routes there stay for other builds, on INFERRED names, because this client never
sends them.

## Open

- Two requests waiting at once: BUILT, unit tests only (no third client). `CMD_REPLY_FRIENDREQ`
  carries `from_pid` and the bridge now sends `Command::RespondToFriendRequestFrom`, so the
  World answers that player's offer and leaves the others standing. A name with no offer behind
  it, or none at all (the other key-value titles, PES5 and PES6), answers the oldest offer as
  before.
- The refusals for a request to someone already a friend (`ERR_INFRIENDLIST`) and a full
  list (`ERR_FRIENDCOUNTFULL`) have the client's error text in the tables but were not
  driven.
- Adding to the Match Block List: `CMD_SET_MATCHREJECTPID` with `is_reject` `YES` is built by
  the task at 0x686620, which the constructors around 0x635d60 and 0x648cd0 create. Which screen offers it was not
  found, so the list was only seen empty.
- Profile page (checked on a client after the fix). Favourite Team and Favourite Players were
  printed as "0" because the client reads them as text; an unset favourite is now empty text
  and the page shows "Unregistered". Number of
  Disconnections is table 0x1c (`LOW_RATE`, `MID_RATE`, `SEMI_HIGH_RATE`, `HIGH_RATE`, shown as
  Low, Moderate, Moderately High, High). A player with no matches is `LOW_RATE` (unit test).
  The test accounts showed "Moderately High" because they have 13 matches, 2 of them
  disconnects (85% finished); the thresholds (95, 90, 80 percent) are CHOSEN, nothing in the
  client sets them.
