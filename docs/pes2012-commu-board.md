# PES 2012 Community Board: the spinner after Create New Topic

Addresses are in a `dump_image` of `pes2012.exe` (flat, byte 0 is 0x400000).

## Observed (2026-10-20)

Community Board, Create New Topic, Next. The client sent
`CMD_CREATE_COMMU_TOPIC` (rqid 265), got `topic_id` 60001, sent
`CMD_GET_BLACKLIST {pid}` (rqid 266) 230 ms later and `CMD_GET_FRIENDLIST
{target_pid}` (rqid 267) 100 ms after that, then sat on a spinner for over two
minutes. Back (Escape) made it send `CMD_GET_COMMU_TOPIC_COMMENT` and the topic
displayed correctly.

## Read from the client

- `CMD_CREATE_COMMU_TOPIC` reply: `topic_id` only (`pes2012_commu_topics.rs`).
  The reply was accepted.
- The scene state machine at `0x6205d0` (state 1 builds `CMD_GET_BLACKLIST`
  with `pid` at `0x620655`, state 2 waits). `0x5dbf10` is the same shape for
  `CMD_GET_FRIENDLIST` with `target_pid`, so the two run in sequence.
- State 2 proceeds only when `0x5297f0` reports that the reply for this
  request's handle has arrived. The handle takes a reply by its `rqid`
  (`0x1112190` / `0x1111f30`, one lookup per request). A reply under any other
  `rqid` is never delivered and the scene waits forever. Then `0x52a000`
  requires `result` NOERR and the reply is parsed.
- Black list parser `0x5304c0`: `list_num`, and per row `blist[i].pid` and
  `blist[i].name` (index spellings at `0x5303d0`: `blist`, `[`, i, `].`, field).
  `count` is not read. Zero rows needs only `list_num` to be absent or 0.
- Friend list parsers `0x5dbd20` and `0x523280`: `friend_num`, per row
  `flist[i].state` and the pid and name fields. Zero rows needs only
  `friend_num` 0, which the server already sent.

## Cause

INFERRED from the server log, consistent with the code above. The server parks
every request by command name and never removes an entry. `CMD_GET_FRIENDLIST`
was still parked from login (rqid 7). The World answers both requests with one
`FriendList` message, and the correlation took the first parked name in the
order friend list, black list, so the black list reply went out under rqid 7
instead of 266. No handle was waiting on 7, so the black list scene never saw
its reply.

## Fix (PES 2012 only)

CHOSEN.

- `WorldBridge::correlation` for `Message::FriendList` on PES 2012 picks the
  highest parked `rqid` among the two commands, since a client numbers its
  requests upward and the newest is the outstanding one.
- `pes2013_social::pes2012_black_list_reply` sends `list_num` and `blist` rows
  (`pid`, `name`) plus the friend list watch push, and no friend list frame:
  the friend scene asks for its own list, answered from `SocialOverview`.

Other titles keep their shapes (PES 2013's black list reply still sends
`count`; `corpus/pes2013/reference` has no `blist` keys, so there is no client
evidence to change it).

## Follow-up: the general rule

CHOSEN. The hazard is general: the parked map keeps every ordinary request
after it is answered, so any message that `answers_any` maps to several
commands can pick a stale one. The audit found these multi-command messages:
`FriendList` (friend list, black list), `RoomJoined` (create-join, join),
`PeerAddresses` (three member-list requests), `QuickMatchCancelled`,
`RoomList` and `Rejected(ListRooms)` (watch plus one-shot list requests), and
the watch pushes `RoomUpdated`, the occupant messages, `LobbyUserList` and
`MatchResult`. Every other module's correlation names a single command, so it
is re-stamped by each new request of that name and cannot go stale. A push
with nothing parked carries rqid 0.

Rule, `bridge::answered_by_newest`: for sets of one-shot requests
(`FriendList`, `RoomJoined`, `PeerAddresses`, `QuickMatchCancelled`) the
highest parked `rqid` wins, for every title using the bridge. Sets containing
a watch keep the preference order, because a watch push is answered under the
watch's own old `rqid` and newest-wins would redirect it. Un-parking on answer
was not chosen: correlation reads the map while the dispatcher shares one
rendered body across recipients, and a watch must stay parked.

## Client run after the fix (OBSERVED, 2026-10-31)

One client, a fresh build: Community Board > Create New Topic, a title and a body, Next. The client sent
`CMD_CREATE_COMMU_TOPIC` then `CMD_GET_BLACKLIST`, both answered NOERR, and opened the new topic with its body
and no spinner.
