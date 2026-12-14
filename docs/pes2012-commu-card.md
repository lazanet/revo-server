# PES 2012 CMD_GET_COMMU_CARD

The card PES 2012 shows after a match, recommending the opponent's community.
Evidence grades: READ (from the client image), OBSERVED (traffic or a running
client), INFERRED, CHOSEN (this project's value).

## Request

READ: the send site is the state machine at `0x61c420` (state 1 builds the
request at `0x61c4a1`). One key, `pid:number`. PES 2013 sends a `plist`
instead. OBSERVED 2026-10-20: `{pid: 34}` after a community league match.

## Reply

READ: state 2 of `0x61c420` calls `0x5297f0` (a reply is present), then
`0x52a000`, which is true when `result` is not
`NOERR`; on an error the handler moves on without a dialog. On `NOERR`,
`0x61c2e0` parses the reply text, looks up `commu_info` and calls the
community record parser `0x5c9a80` with a count of 1, then copies the 0x89
dwords of the parsed record into the card object. No other key of the reply is
read: PES 2013's `pid`, `pname` and `xuid` are not.

`0x5c9a80` is the same parser, called the same way (`"commu_info"`, count 1),
that reads the reply to `CMD_GET_COMMU_INFO` (call at `0x551b0b`), so the card
record is the info record. Its slot table is read by `0xd3a680`, where every
key is required (a missing key takes the branch at `0xd3a7ac`):

- numbers: `commu_id`, `member_count`, `logon_member_count`,
  `total_match_count`, `total_legends_count`, `total_league_count`,
  `now_league_count`, `versus_match_count`, `versus_win_average`,
  `update_date`, `start_time`, `end_time`
- texts: `commu_name`, `commu_description`, `invite_only`, `password`
- the `week` text array and the `owner_info` record list, the latter read by
  `0x5c4270` (player record with `is_restricted`)

## Implementation

- `crates/pes-era-keyvalue/src/pes2013_commu.rs`: the request is routed to the
  World (`Command::DescribeGroupOf`) from `pid` as well as `plist`; the old
  fixed `ERR_DATANOTFOUND` answer is gone. Only `CMD_GET_COMMU_INDUCEMENT`
  keeps its fixed answer.
- `crates/pes-era-keyvalue/src/pes2011_commu.rs`: `render_2012` answers
  `Message::GroupCard` with `commu_info` as a list of one, built by the same
  `record_2012(summary(..))` as the info reply, so every required key is
  present. Values the World has no data for are CHOSEN as in the info reply
  (`total_legends_count`, `total_league_count`, `now_league_count`,
  `versus_match_count`, `versus_win_average` are 0; `invite_only` is `NO`;
  `password` is empty; `week` is seven `YES`; `is_restricted` is `NO`).
- CHOSEN: when the World names no community to recommend the reply is
  `ERR_DATANOTFOUND` (the command's own error, skipped silently by the
  client). The World never recommends a community the asker is already in, so
  after a match between two members of one community the card stays empty.
  INFERRED: the client does not itself check membership, so sending that
  community would show it; not done, to keep PES 2013's behavior.

## Open

Needs a retail client: play a community match between a member of a community
and a player of a different one; the card after the match should show that
community's name and member counts.
