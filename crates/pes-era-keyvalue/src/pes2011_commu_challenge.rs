//! The live challenge flow of PES 2011 and PES 2012 community matches, and of
//! PES 2012 community versus matches.
//!
//! READ (2026-10-19) from `pes2011.exe` and a dump of `pes2012.exe`: each
//! command's builder, the push and list parsers (slot tables, every key
//! required) and the per-command error tables.
//!
//! # What the clients send and read
//!
//! | command | title | sends | reads |
//! |---|---|---|---|
//! | `CMD_APPLY_COMMU_MATCH` | both | `match_id`, `room_id`; 2012 adds `recv_timeout` (500) | `result` only |
//! | `CMD_REPLY_COMMU_MATCH` | both | `match_id`, `reply` (`YES`/`NO`) | `result` only |
//! | `CMD_CANCEL_COMMU_MATCH` | both | `match_id` | `result` only |
//! | `CMD_WATCH_COMMU_MATCH` | both | nothing (arms) | push: `compe_id`, `match_id`, `from_pid`, `room_id` at the root |
//! | `CMD_WATCH_COMMU_MATCH_WAITING` | both | nothing (arms) | push: `player_num` (at most 2), `player_list` (player records); a `result` other than `NOERR` is `ERR_COMMUMATCHCANCELED` |
//! | `CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST` | both | nothing | `match_list_num` (at most 38), `match_list`: 2011 `match_id`, `home_team_info`, `away_team_info`; 2012 adds `room_id` and `apply_receive` (`FALSE`/`TRUE`) |
//! | `CMD_REQWATCHL_COMMU_MATCHLIST` | both | `compe_id` | `match_list_num` (at most 38), `match_list`: `match_status` (room-state enum), `match` (the playable element), two score records |
//! | `CMD_APPLY_COMMU_VERSUSMATCH` | 2012 | `versus_commu_id`, `room_id`, `my_team_id`, `recv_timeout` (300) | `result` only |
//! | `CMD_REPLY_COMMU_VERSUSMATCH` | 2012 | `versusmatch_id` | `result` only |
//! | `CMD_CANCEL_COMMU_VERSUSMATCH` | 2012 | nothing | `result` only |
//! | `CMD_WATCH_COMMU_VERSUSMATCH_WAITING` | 2012 | nothing (arms) | push: `player_list`; the same `ERR_COMMUMATCHCANCELED` |
//! | `CMD_REQWATCHL_COMMU_PLAYABLEVERSUSMATCHLIST` | 2012 | nothing | `match_list_num` (at most 20), `match_list`: `versusmatch_id`, `room_id`, `team_id`, `commu_info`, `apply_user_info` |
//!
//! Neither image has the names `CMD_WATCH_COMMU_MATCHLIST` or
//! `CMD_WATCH_COMMU_PLAYABLEMATCHLIST`; the lists are the replies to their
//! `REQWATCHL` requests and nothing else is pushed under those names.
//!
//! The error tables name how each command can fail: `APPLY_COMMU_MATCH` has
//! `COMMUNOTEXIST`, `COMMUCOMPENOTEXIST`, `MATCHNOTEXIST`, `TARGETINGAME`,
//! `PLAYERNOTINCOMPE`, `BUSY`, `COMMUMATCHREFUSED`; `REPLY_COMMU_MATCH` has
//! `MATCHNOTEXIST` and `COMMUMATCHCANCELED`; `CANCEL_COMMU_MATCH` has
//! `PLAYERISNOTGAMER`; the versus apply has `TIMEOUT`, `PLAYERNOTINCOMMU`,
//! `INVALIDARG`; the versus cancel `MATCHNOTEXIST`.
//!
//! # The state machine
//!
//! INFERRED from those tables and from the client's screens (the challenged
//! player's dialog is built from the `WATCH_COMMU_MATCH` push and shows the
//! players of the `WAITING` push; its Yes and No buttons send the reply). Not
//! yet seen live.
//!
//! 1. The challenger picks a fixture from the playable list, opens a room,
//!    and sends `APPLY` with the fixture (`match_id`) and the room. The
//!    server holds the reply to it.
//! 2. The server pushes the member named by the fixture a `WAITING` (the two
//!    players, challenger first) and then the `WATCH_COMMU_MATCH` push.
//! 3. The challenged player answers `REPLY` yes or no and is acknowledged.
//!    The held `APPLY` is then answered: `NOERR` for a yes, `COMMUMATCHREFUSED`
//!    for a no, a timeout or a player gone. A yes sends the challenged player
//!    to the challenger's room (`room_id`); the match is the room's, played
//!    and booked as any community room match is.
//! 4. The challenger may `CANCEL` while it is open: acknowledged, and the
//!    challenged player gets a `WAITING` push with `ERR_COMMUMATCHCANCELED`,
//!    which closes the dialog. A `REPLY` that comes after is refused with the
//!    same code.
//! 5. A versus challenge is open to the members of every other community and
//!    found in the versus list; a `REPLY` takes it, answering the held
//!    `APPLY` with `NOERR` and sending both players a `WAITING`. Unanswered
//!    for `recv_timeout` it ends with `ERR_TIMEOUT`.
//!
//! # What the server keeps
//!
//! A fixture is `home_cell * 100 + away_cell` of the league the asker has
//! joined (CHOSEN; the World's cells are 1 to 20). A league with home and away
//! off has one fixture for a pair, numbered lower cell first. The challenge
//! itself is the World's ([`pes_world::member_challenge`]); this module
//! resolves a fixture to the member who holds the other cell and renders the
//! World's notices in each client's shape. The live-match list
//! (`REQWATCHL_COMMU_MATCHLIST`) is empty: no spectating exists.

use pes_proto::{KvMessage, Title};
use pes_world::ids::{GroupId, ProfileId};
use pes_world::member_challenge::{Call, Ending, Kind, Notice, Op, Refusal, Request, Target, View};

use crate::envelope::{self, ResultCode};
use crate::pes2011_commu_league::{self as league, Who};
use crate::player_settings::PlayerSettings;

pub const APPLY_MATCH: &str = "CMD_APPLY_COMMU_MATCH";
pub const REPLY_MATCH: &str = "CMD_REPLY_COMMU_MATCH";
pub const CANCEL_MATCH: &str = "CMD_CANCEL_COMMU_MATCH";
pub const APPLY_VERSUS: &str = "CMD_APPLY_COMMU_VERSUSMATCH";
pub const REPLY_VERSUS: &str = "CMD_REPLY_COMMU_VERSUSMATCH";
pub const CANCEL_VERSUS: &str = "CMD_CANCEL_COMMU_VERSUSMATCH";
pub const PLAYABLE: &str = "CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST";
pub const PLAYABLE_VERSUS: &str = "CMD_REQWATCHL_COMMU_PLAYABLEVERSUSMATCHLIST";
pub const MATCH_LIST: &str = "CMD_REQWATCHL_COMMU_MATCHLIST";
pub const WATCH_MATCH: &str = "CMD_WATCH_COMMU_MATCH";
pub const WATCH_WAITING: &str = "CMD_WATCH_COMMU_MATCH_WAITING";
pub const WATCH_VERSUS_WAITING: &str = "CMD_WATCH_COMMU_VERSUSMATCH_WAITING";

/// The most entries a playable list carries: the parser refuses 39 or more.
/// READ.
const PLAYABLE_MAX: usize = 38;
/// The most entries a versus list carries: the parser refuses 21. READ.
const VERSUS_MAX: usize = 20;

const COMMANDS_2011: &[&str] = &[APPLY_MATCH, REPLY_MATCH, CANCEL_MATCH, PLAYABLE, MATCH_LIST];

const COMMANDS_2012: &[&str] = &[
    APPLY_MATCH,
    REPLY_MATCH,
    CANCEL_MATCH,
    PLAYABLE,
    MATCH_LIST,
    APPLY_VERSUS,
    REPLY_VERSUS,
    CANCEL_VERSUS,
    PLAYABLE_VERSUS,
];

/// The commands `title` is served here.
pub fn commands(title: Title) -> &'static [&'static str] {
    match title {
        Title::Pes2011 => COMMANDS_2011,
        Title::Pes2012 => COMMANDS_2012,
        _ => &[],
    }
}

/// Every name served for either title, for the allow lists.
pub fn all() -> impl Iterator<Item = &'static str> {
    COMMANDS_2012.iter().chain(COMMANDS_2011).copied()
}

fn number(request: &KvMessage, key: &str) -> Option<i64> {
    request
        .num(key)
        .or_else(|| request.text(key)?.trim().parse().ok())
}

/// The fixture two cells play.
pub fn fixture_id(home: i64, away: i64) -> i64 {
    home * 100 + away
}

fn profile(pid: i64) -> ProfileId {
    ProfileId(pid as u32 as i32)
}

fn pid(profile: ProfileId) -> i64 {
    i64::from(profile.0 as u32)
}

/// What the asker's request is to the World, for the commands here. A fixture
/// that cannot be resolved is a refusal the World relays, so the reply takes
/// the same path as every other.
pub fn request(store: &PlayerSettings, who: &Who, request: &KvMessage) -> Option<Request> {
    let command = request.command()?;
    if !commands(who.title).contains(&command) {
        return None;
    }
    let hold = number(request, "recv_timeout").unwrap_or(0).clamp(0, 3600) as u32;
    Some(match command {
        APPLY_MATCH => {
            let fixture = number(request, "match_id").unwrap_or(0);
            let room = number(request, "room_id").unwrap_or(0);
            match resolve(store, who, fixture) {
                Ok((group, scope, target)) => Request::Apply(Call {
                    kind: Kind::Match,
                    group,
                    target: Target::Member(target),
                    scope,
                    token: fixture,
                    room,
                    team: 0,
                    hold_secs: hold,
                }),
                Err(why) => refuse(Op::Apply, Kind::Match, why),
            }
        }
        REPLY_MATCH => Request::Reply {
            kind: Kind::Match,
            id: number(request, "match_id").unwrap_or(0),
            accept: request.text("reply") == Some("YES"),
        },
        CANCEL_MATCH => Request::Cancel {
            kind: Kind::Match,
            token: number(request, "match_id"),
        },
        PLAYABLE => Request::List { kind: Kind::Match },
        APPLY_VERSUS => Request::Apply(Call {
            kind: Kind::Versus,
            group: GroupId(number(request, "versus_commu_id").unwrap_or(0) as i32),
            target: Target::Rivals,
            scope: 0,
            token: 0,
            room: number(request, "room_id").unwrap_or(0),
            team: number(request, "my_team_id").unwrap_or(0),
            hold_secs: hold,
        }),
        REPLY_VERSUS => Request::Reply {
            kind: Kind::Versus,
            id: number(request, "versusmatch_id").unwrap_or(0),
            accept: true,
        },
        CANCEL_VERSUS => Request::Cancel {
            kind: Kind::Versus,
            token: None,
        },
        PLAYABLE_VERSUS => Request::List { kind: Kind::Versus },
        _ => return None,
    })
}

fn refuse(op: Op, kind: Kind, why: Refusal) -> Request {
    Request::Refuse { op, kind, why }
}

/// The community, league and member a fixture of the asker's league names.
fn resolve(
    store: &PlayerSettings,
    who: &Who,
    fixture: i64,
) -> Result<(GroupId, i64, ProfileId), Refusal> {
    let (l, mine) = league::joined_league(store, who.player).ok_or(Refusal::NoLeague)?;
    if mine.cell == 0 {
        return Err(Refusal::NotInLeague);
    }
    let (a, b) = (fixture / 100, fixture % 100);
    if !(1..=league::CELLS).contains(&a) || !(1..=league::CELLS).contains(&b) || a == b {
        return Err(Refusal::NoSuchMatch);
    }
    let other = if a == mine.cell {
        b
    } else if b == mine.cell {
        a
    } else {
        return Err(Refusal::NotInLeague);
    };
    let key = if l.home_and_away() {
        (a, b)
    } else {
        (a.min(b), a.max(b))
    };
    if !l.home_and_away() && (a, b) != key {
        return Err(Refusal::NoSuchMatch);
    }
    if league::results(store, &l).contains_key(&key) {
        return Err(Refusal::NoSuchMatch);
    }
    let opponent = league::entries(store, &l)
        .into_iter()
        .find(|e| e.cell == other)
        .ok_or(Refusal::NoSuchMatch)?;
    Ok((GroupId(l.commu as i32), l.id, profile(opponent.pid)))
}

/// The reply to one of the commands that the World does not answer: the
/// live-match list, which is empty.
pub fn answer(title: Title, request: &KvMessage) -> Option<KvMessage> {
    let command = request.command()?;
    if command != MATCH_LIST || !commands(title).contains(&command) {
        return None;
    }
    let mut r = envelope::reply_to(request, ResultCode::NoErr);
    r.set_num("match_list_num", 0);
    r.set_list("match_list", Vec::new());
    Some(r)
}

fn apply_command(kind: Kind) -> &'static str {
    match kind {
        Kind::Match => APPLY_MATCH,
        Kind::Versus => APPLY_VERSUS,
    }
}

fn reply_command(kind: Kind) -> &'static str {
    match kind {
        Kind::Match => REPLY_MATCH,
        Kind::Versus => REPLY_VERSUS,
    }
}

fn cancel_command(kind: Kind) -> &'static str {
    match kind {
        Kind::Match => CANCEL_MATCH,
        Kind::Versus => CANCEL_VERSUS,
    }
}

fn list_command(kind: Kind) -> &'static str {
    match kind {
        Kind::Match => PLAYABLE,
        Kind::Versus => PLAYABLE_VERSUS,
    }
}

fn waiting_command(kind: Kind) -> &'static str {
    match kind {
        Kind::Match => WATCH_WAITING,
        Kind::Versus => WATCH_VERSUS_WAITING,
    }
}

/// The command a notice answers or pushes under, which is how the connection's
/// outstanding request (or armed watch) is found.
pub fn command_of(notice: &Notice) -> &'static str {
    match notice {
        Notice::Refused { op, kind, .. } => match op {
            Op::Apply => apply_command(*kind),
            Op::Reply => reply_command(*kind),
            Op::Cancel => cancel_command(*kind),
            Op::List => list_command(*kind),
        },
        Notice::Settled { view, .. } => apply_command(view.kind),
        Notice::Cancelled(view) => cancel_command(view.kind),
        Notice::Replied { view, .. } => reply_command(view.kind),
        Notice::Incoming(_) => WATCH_MATCH,
        Notice::Withdrawn { view, .. } | Notice::Waiting { view, .. } => waiting_command(view.kind),
        Notice::Listing { kind, .. } => list_command(*kind),
    }
}

/// The client's own error name for a refusal.
fn refusal_code(op: Op, kind: Kind, why: Refusal) -> &'static str {
    use Refusal::*;
    match (kind, op, why) {
        (_, _, NoLeague) => "ERR_COMMUCOMPENOTEXIST",
        (_, _, NoSuchMatch) => "ERR_MATCHNOTEXIST",
        (_, _, NotInLeague) => "ERR_PLAYERNOTINCOMPE",
        (Kind::Match, Op::Apply, NoGroup) => "ERR_COMMUNOTEXIST",
        (Kind::Match, Op::Apply, NotMember) => "ERR_PLAYERNOTINCOMPE",
        (Kind::Match, Op::Apply, TargetAbsent) => "ERR_COMMUMATCHREFUSED",
        (Kind::Match, Op::Apply, TargetInGame) => "ERR_TARGETINGAME",
        (Kind::Match, Op::Apply, Busy) => "ERR_BUSY",
        (Kind::Match, Op::Reply, Gone) => "ERR_COMMUMATCHCANCELED",
        (Kind::Match, Op::Reply, _) => "ERR_COMMUNOTEXIST",
        (Kind::Match, Op::Cancel, _) => "ERR_PLAYERISNOTGAMER",
        (Kind::Match, _, _) => "ERR_MATCHNOTEXIST",
        (Kind::Versus, Op::Apply, NoGroup) => "ERR_COMMUNOTEXIST",
        (Kind::Versus, Op::Apply, _) => "ERR_INVALIDARG",
        (Kind::Versus, Op::Reply, NotMember) => "ERR_PLAYERNOTINCOMMU",
        (Kind::Versus, Op::Reply, _) => "ERR_COMMUNOTEXIST",
        (Kind::Versus, Op::Cancel, _) => "ERR_MATCHNOTEXIST",
        (Kind::Versus, Op::List, _) => "ERR_DATABASE",
    }
}

/// The error a held apply ends with when nobody said yes.
fn ending_code(kind: Kind, ending: Ending) -> &'static str {
    match (kind, ending) {
        (Kind::Versus, _) => "ERR_TIMEOUT",
        _ => "ERR_COMMUMATCHREFUSED",
    }
}

fn frame(command: &str, result: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::RESULT, result);
    m
}

fn players(pids: &[ProfileId]) -> Vec<KvMessage> {
    pids.iter()
        .map(|p| league::player_record(pid(*p), true))
        .collect()
}

/// A community record in PES 2012's shape (the joined list's, `0x5c9a80`) for
/// the challenger's community, with what the World does not keep at 0.
fn commu_record(view: &View) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("commu_id", i64::from(view.group.0));
    for key in [
        "member_count",
        "logon_member_count",
        "total_match_count",
        "total_legends_count",
        "total_league_count",
        "now_league_count",
        "versus_match_count",
        "versus_win_average",
        "start_time",
        "end_time",
    ] {
        m.set_num(key, 0);
    }
    m.set_num("update_date", crate::pes2013_match::now());
    m.set_text("commu_name", &view.group_name);
    m.set_text("commu_description", "");
    m.set_text("invite_only", "NO");
    m.set_text("password", "");
    m.set_text_array("week", &["YES"; 7]);
    m.set_list(
        "owner_info",
        vec![league::player_record(pid(view.from), true)],
    );
    m
}

/// The playable list: every fixture the asker's cell can play against an
/// entered cell, with the open challenges laid over them.
fn playable(store: &PlayerSettings, title: Title, me: i64, views: &[View]) -> Vec<KvMessage> {
    let Some((l, mine)) = league::joined_league(store, me) else {
        return Vec::new();
    };
    if mine.cell == 0 {
        return Vec::new();
    }
    let entries = league::entries(store, &l);
    let played = league::results(store, &l);
    let mut out = Vec::new();
    for other in entries
        .iter()
        .map(|e| e.cell)
        .filter(|c| *c > 0 && *c != mine.cell)
    {
        let keys = if l.home_and_away() {
            vec![(mine.cell, other), (other, mine.cell)]
        } else {
            vec![(mine.cell.min(other), mine.cell.max(other))]
        };
        for key in keys {
            if played.contains_key(&key) || out.len() >= PLAYABLE_MAX {
                continue;
            }
            let id = fixture_id(key.0, key.1);
            let open = views.iter().find(|v| v.token == id);
            let mut m = KvMessage::new();
            m.set_num("match_id", id);
            if title == Title::Pes2012 {
                m.set_num("room_id", open.map_or(0, |v| v.room));
                m.set_text(
                    "apply_receive",
                    if open.is_some_and(|v| v.to == Some(profile(me))) {
                        "TRUE"
                    } else {
                        "FALSE"
                    },
                );
            }
            m.set_list(
                "home_team_info",
                vec![league::cell_of(title, &entries, key.0)],
            );
            m.set_list(
                "away_team_info",
                vec![league::cell_of(title, &entries, key.1)],
            );
            out.push(m);
        }
    }
    out
}

/// What the World's `notice` is in `title`'s shape, for the connection of
/// player `me`.
pub fn render(
    store: &PlayerSettings,
    title: Title,
    me: Option<i64>,
    notice: &Notice,
) -> Vec<KvMessage> {
    let command = command_of(notice);
    match notice {
        Notice::Refused { op, kind, why } => {
            vec![frame(command, refusal_code(*op, *kind, *why))]
        }
        Notice::Settled { view, result } => vec![frame(
            command,
            match result {
                Ok(()) => ResultCode::NoErr.as_str(),
                Err(e) => ending_code(view.kind, *e),
            },
        )],
        Notice::Cancelled(_) => vec![frame(command, ResultCode::NoErr.as_str())],
        Notice::Replied { .. } => vec![frame(command, ResultCode::NoErr.as_str())],
        Notice::Incoming(view) => {
            let mut m = frame(command, ResultCode::NoErr.as_str());
            m.set_num("compe_id", view.scope);
            m.set_num("match_id", view.token);
            m.set_num("from_pid", pid(view.from));
            m.set_num("room_id", view.room);
            vec![m]
        }
        Notice::Withdrawn { .. } => vec![frame(command, "ERR_COMMUMATCHCANCELED")],
        Notice::Waiting { players: p, .. } => {
            let list = players(p);
            let mut m = frame(command, ResultCode::NoErr.as_str());
            m.set_num("player_num", list.len() as i64);
            m.set_list("player_list", list);
            vec![m]
        }
        Notice::Listing { kind, views } => {
            let list = match kind {
                Kind::Match => me
                    .map(|me| playable(store, title, me, views))
                    .unwrap_or_default(),
                Kind::Versus => views
                    .iter()
                    .take(VERSUS_MAX)
                    .map(|v| {
                        let mut m = KvMessage::new();
                        m.set_num("versusmatch_id", i64::from(v.id));
                        m.set_num("room_id", v.room);
                        m.set_num("team_id", v.team);
                        m.set_list("commu_info", vec![commu_record(v)]);
                        m.set_list(
                            "apply_user_info",
                            vec![league::player_record(pid(v.from), true)],
                        );
                        m
                    })
                    .collect(),
            };
            let mut m = frame(command, ResultCode::NoErr.as_str());
            m.set_num("match_list_num", list.len() as i64);
            m.set_list("match_list", list);
            // READ (`crate::catalog::write_empty_watched_list`): the client's
            // generic list watch fails without it and the session drops.
            m.set_text("list_type", "ADD");
            vec![m]
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::pes2011_commu_league as lg;
    use crate::pes2013_commu::Pes2013Commu;
    use crate::service::ContextHandler;
    use pes_world::command::{Effect, Message};
    use pes_world::ids::{ConnId, LobbyId, UserId};
    use pes_world::model::{Account, Name, Profile, RelayPolicy};
    use pes_world::{Command, LobbyConfig, World};

    static NEXT_CONN: AtomicU64 = AtomicU64::new(1_000);

    struct Rig {
        world: World,
        handler: Pes2013Commu,
        title: Title,
        /// Profile n is connection `conns[n - 1]`.
        conns: Vec<ConnId>,
        reds: GroupId,
        blues: GroupId,
        league: i64,
    }

    fn msg(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, 1)
            .set_text(envelope::MSG, command);
        m
    }

    fn who(title: Title, player: i64, commu: GroupId) -> Who {
        Who {
            title,
            player,
            commu: Some(i64::from(commu.0)),
            owner: Some(1),
            now: 1_000,
        }
    }

    /// Players 1, 2 and 3 are in the community Reds, which player 1 leads;
    /// players 2 and 3 are in its league, in cells 1 and 2. Player 4 leads
    /// the community Blues.
    fn rig(title: Title) -> Rig {
        let mut world = World::new([LobbyConfig {
            id: LobbyId(1),
            name: "Lobby".into(),
            capacity: 100,
            max_rooms: 8,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title,
        }]);
        world.set_now(1_000);
        let mut conns = Vec::new();
        for n in 1..=4u32 {
            let conn = ConnId(NEXT_CONN.fetch_add(1, Ordering::SeqCst));
            world.apply(Command::Connected { conn, title });
            world.apply(Command::Authenticated {
                conn,
                account: Account {
                    id: UserId(n),
                    display_name: Name::new(format!("user{n}")),
                    external_id: None,
                    relay: RelayPolicy::Direct,
                },
                profiles: vec![Profile::new(
                    ProfileId(n as i32),
                    UserId(n),
                    Name::new(format!("p{n}")),
                )],
            });
            world.apply(Command::SelectProfile {
                conn,
                profile: ProfileId(n as i32),
            });
            crate::bridge::note_selected(conn, ProfileId(n as i32));
            conns.push(conn);
        }
        let found = |world: &mut World, leader: ConnId, name: &str| {
            let out = world.apply(Command::CreateGroup {
                conn: leader,
                name: name.into(),
            });
            out.effects
                .iter()
                .find_map(|e| match e {
                    Effect::Send {
                        message: Message::GroupCreated { group },
                        ..
                    } => Some(*group),
                    _ => None,
                })
                .expect("group created")
        };
        let reds = found(&mut world, conns[0], "Reds");
        let blues = found(&mut world, conns[3], "Blues");
        for member in [1usize, 2] {
            world.apply(Command::InviteToGroup {
                conn: conns[0],
                profile: ProfileId(member as i32 + 1),
            });
            world.apply(Command::RespondToGroupInvite {
                conn: conns[member],
                accept: true,
            });
        }
        // The league lives in the store; the setup uses PES 2011's shapes,
        // which the store does not distinguish.
        let store = PlayerSettings::default();
        let run = |who: &Who, request: &KvMessage| {
            lg::apply(&store, who, request);
        };
        let w1 = who(Title::Pes2011, 1, reds);
        let mut create = msg(lg::CREATE);
        create
            .set_text("compe_name", "Cup")
            .set_text("match_time", "TIME_10")
            .set_text("injury", "NO")
            .set_num("ball_type", 1)
            .set_text("home_and_away", "NO")
            .set_text("comment", "");
        run(&w1, &create);
        let league = i64::from(reds.0) * 1000 + 1;
        for (player, cell) in [(2, 1), (3, 2)] {
            let w = who(Title::Pes2011, player, reds);
            let mut join = msg(lg::JOIN);
            join.set_num("compe_id", league);
            run(&w, &join);
            let mut entry = msg(lg::ENTRY_CELL);
            entry.set_num("cell_id", cell);
            run(&w, &entry);
        }
        Rig {
            world,
            handler: Pes2013Commu::enabled_for(title, store),
            title,
            conns,
            reds,
            blues,
            league,
        }
    }

    impl Rig {
        fn conn(&self, player: usize) -> ConnId {
            self.conns[player - 1]
        }

        /// What every connection is sent for `effects`, rendered as its title
        /// would, in order.
        fn render(&self, out: &pes_world::Outcome) -> Vec<(usize, KvMessage)> {
            let mut frames = Vec::new();
            for effect in &out.effects {
                let (targets, message) = match effect {
                    Effect::Send { conn, message } => (vec![*conn], message),
                    Effect::Broadcast { conns, message } => (conns.clone(), message),
                    Effect::Disconnect { .. } => continue,
                };
                for conn in targets {
                    let Some(player) = self.conns.iter().position(|c| *c == conn) else {
                        continue;
                    };
                    for m in self.handler.render_world_for(conn, message) {
                        frames.push((player + 1, m));
                    }
                }
            }
            frames
        }

        /// Player `player` sends `request`; everything the clients are sent.
        fn send(&mut self, player: usize, request: &KvMessage) -> Vec<(usize, KvMessage)> {
            let conn = self.conn(player);
            let command = self
                .handler
                .world_command(conn, request)
                .unwrap_or_else(|| panic!("{:?} not routed", request.command()));
            let out = self.world.apply(command);
            self.render(&out)
        }

        fn disconnect(&mut self, player: usize) -> Vec<(usize, KvMessage)> {
            let out = self.world.apply(Command::Disconnected {
                conn: self.conn(player),
            });
            self.render(&out)
        }

        fn tick(&mut self, now: i64) -> Vec<(usize, KvMessage)> {
            self.world.set_now(now);
            let out = self.world.apply(Command::Tick);
            self.render(&out)
        }
    }

    fn apply_match(fixture: i64, room: i64, title: Title) -> KvMessage {
        let mut m = msg(APPLY_MATCH);
        m.set_num("match_id", fixture).set_num("room_id", room);
        if title == Title::Pes2012 {
            m.set_num("recv_timeout", 500);
        }
        m
    }

    fn reply_match(fixture: i64, yes: bool) -> KvMessage {
        let mut m = msg(REPLY_MATCH);
        m.set_num("match_id", fixture)
            .set_text("reply", if yes { "YES" } else { "NO" });
        m
    }

    fn cancel_match(fixture: i64) -> KvMessage {
        let mut m = msg(CANCEL_MATCH);
        m.set_num("match_id", fixture);
        m
    }

    fn only(frames: &[(usize, KvMessage)], player: usize) -> Vec<&KvMessage> {
        frames
            .iter()
            .filter(|(p, _)| *p == player)
            .map(|(_, m)| m)
            .collect()
    }

    fn result(m: &KvMessage) -> &str {
        m.text(envelope::RESULT).unwrap_or("")
    }

    const TITLES: [Title; 2] = [Title::Pes2011, Title::Pes2012];

    #[test]
    fn a_challenge_is_pushed_to_the_member_named_and_a_yes_releases_the_apply() {
        for title in TITLES {
            let mut r = rig(title);
            let frames = r.send(2, &apply_match(102, 55, title));
            // The challenger hears nothing yet: the apply is held.
            assert!(only(&frames, 2).is_empty(), "{title:?}");
            let to_3 = only(&frames, 3);
            assert_eq!(to_3.len(), 2, "{title:?}");
            assert_eq!(to_3[0].command(), Some(WATCH_WAITING));
            assert_eq!(to_3[0].num("player_num"), Some(2));
            let players = to_3[0].list("player_list").unwrap();
            assert_eq!(players[0].num("pid"), Some(2));
            assert_eq!(players[1].num("pid"), Some(3));
            assert_eq!(to_3[1].command(), Some(WATCH_MATCH));
            assert_eq!(to_3[1].num("compe_id"), Some(r.league));
            assert_eq!(to_3[1].num("match_id"), Some(102));
            assert_eq!(to_3[1].num("from_pid"), Some(2));
            assert_eq!(to_3[1].num("room_id"), Some(55));

            let frames = r.send(3, &reply_match(102, true));
            let to_2 = only(&frames, 2);
            assert_eq!(to_2[0].command(), Some(APPLY_MATCH));
            assert_eq!(result(to_2[0]), "NOERR");
            // What ends the challenger's wait: both players named.
            assert!(
                to_2.iter()
                    .any(|m| m.command() == Some(WATCH_WAITING) && m.num("player_num") == Some(2)),
                "{title:?}"
            );
            let to_3 = only(&frames, 3);
            assert_eq!(to_3[0].command(), Some(REPLY_MATCH));
            assert_eq!(result(to_3[0]), "NOERR");
        }
    }

    #[test]
    fn a_refusal_reaches_the_challenger_as_the_clients_own_error() {
        for title in TITLES {
            let mut r = rig(title);
            r.send(2, &apply_match(102, 55, title));
            let frames = r.send(3, &reply_match(102, false));
            assert_eq!(result(only(&frames, 2)[0]), "ERR_COMMUMATCHREFUSED");
            assert_eq!(result(only(&frames, 3)[0]), "NOERR");
        }
    }

    #[test]
    fn a_cancel_closes_the_challenged_players_dialog_and_voids_the_answer() {
        for title in TITLES {
            let mut r = rig(title);
            r.send(2, &apply_match(102, 55, title));
            let frames = r.send(2, &cancel_match(102));
            assert_eq!(only(&frames, 2)[0].command(), Some(CANCEL_MATCH));
            assert_eq!(result(only(&frames, 2)[0]), "NOERR");
            let closed = only(&frames, 3);
            assert_eq!(closed[0].command(), Some(WATCH_WAITING));
            assert_eq!(result(closed[0]), "ERR_COMMUMATCHCANCELED");
            let late = r.send(3, &reply_match(102, true));
            assert_eq!(result(only(&late, 3)[0]), "ERR_COMMUMATCHCANCELED");
            // Cancelling again: nothing of the sender's is open.
            let again = r.send(2, &cancel_match(102));
            assert_eq!(result(only(&again, 2)[0]), "ERR_PLAYERISNOTGAMER");
        }
    }

    #[test]
    fn an_unanswered_challenge_times_out_for_both() {
        for title in TITLES {
            let mut r = rig(title);
            r.send(2, &apply_match(102, 55, title));
            let held = if title == Title::Pes2012 { 300 } else { 120 };
            assert!(r.tick(1_000 + held - 1).is_empty());
            let frames = r.tick(1_000 + held);
            assert_eq!(result(only(&frames, 2)[0]), "ERR_COMMUMATCHREFUSED");
            assert_eq!(result(only(&frames, 3)[0]), "ERR_COMMUMATCHCANCELED");
        }
    }

    #[test]
    fn a_member_who_logs_off_mid_challenge_settles_it() {
        for title in TITLES {
            let mut r = rig(title);
            r.send(2, &apply_match(102, 55, title));
            let frames = r.disconnect(3);
            assert_eq!(result(only(&frames, 2)[0]), "ERR_COMMUMATCHREFUSED");

            let mut r = rig(title);
            r.send(2, &apply_match(102, 55, title));
            let frames = r.disconnect(2);
            assert_eq!(result(only(&frames, 3)[0]), "ERR_COMMUMATCHCANCELED");
            let late = r.send(3, &reply_match(102, true));
            assert_eq!(result(only(&late, 3)[0]), "ERR_COMMUMATCHCANCELED");
        }
    }

    #[test]
    fn a_fixture_that_cannot_be_played_is_refused_by_name() {
        for title in TITLES {
            let mut r = rig(title);
            let code = |r: &mut Rig, player, fixture| {
                let frames = r.send(player, &apply_match(fixture, 55, title));
                result(only(&frames, player)[0]).to_string()
            };
            // Cell 7 is empty, 0 and 2020 are not fixtures.
            assert_eq!(code(&mut r, 2, 107), "ERR_MATCHNOTEXIST");
            assert_eq!(code(&mut r, 2, 0), "ERR_MATCHNOTEXIST");
            assert_eq!(code(&mut r, 2, 2020), "ERR_MATCHNOTEXIST");
            // Without home and away the lower cell is home.
            assert_eq!(code(&mut r, 2, 201), "ERR_MATCHNOTEXIST");
            // Neither cell is the asker's.
            assert_eq!(code(&mut r, 2, 304), "ERR_PLAYERNOTINCOMPE");
            // In the community, not in the league.
            assert_eq!(code(&mut r, 1, 102), "ERR_COMMUCOMPENOTEXIST");
        }
    }

    #[test]
    fn a_busy_or_absent_member_is_refused_by_name() {
        for title in TITLES {
            let mut r = rig(title);
            r.send(2, &apply_match(102, 55, title));
            let frames = r.send(2, &apply_match(102, 56, title));
            assert_eq!(result(only(&frames, 2)[0]), "ERR_BUSY");
            let mut r = rig(title);
            r.disconnect(3);
            let frames = r.send(2, &apply_match(102, 55, title));
            assert_eq!(result(only(&frames, 2)[0]), "ERR_COMMUMATCHREFUSED");
        }
    }

    #[test]
    fn the_playable_list_has_each_clients_element_and_follows_the_challenge() {
        for title in TITLES {
            let mut r = rig(title);
            let frames = r.send(3, &msg(PLAYABLE));
            let list = only(&frames, 3)[0];
            assert_eq!(list.command(), Some(PLAYABLE));
            assert_eq!(list.num("match_list_num"), Some(1));
            let m = &list.list("match_list").unwrap()[0];
            assert_eq!(m.num("match_id"), Some(102));
            assert_eq!(m.list("home_team_info").unwrap()[0].num("cell_id"), Some(1));
            assert_eq!(m.list("away_team_info").unwrap()[0].num("cell_id"), Some(2));
            if title == Title::Pes2012 {
                assert_eq!(m.num("room_id"), Some(0));
                assert_eq!(m.text("apply_receive"), Some("FALSE"));
            } else {
                assert!(m.get("apply_receive").is_none());
            }
            // The challenge pushes the changed list to the one it names.
            let frames = r.send(2, &apply_match(102, 55, title));
            let pushed = only(&frames, 3);
            let list = pushed
                .iter()
                .find(|m| m.command() == Some(PLAYABLE))
                .expect("list pushed");
            let m = &list.list("match_list").unwrap()[0];
            if title == Title::Pes2012 {
                assert_eq!(m.num("room_id"), Some(55));
                assert_eq!(m.text("apply_receive"), Some("TRUE"));
            }
        }
    }

    #[test]
    fn the_live_match_list_is_empty_and_a_challenge_command_is_not_answered_directly() {
        let r = rig(Title::Pes2011);
        let reply = answer(Title::Pes2011, &msg(MATCH_LIST)).unwrap();
        assert_eq!(reply.num("match_list_num"), Some(0));
        assert!(answer(Title::Pes2011, &msg(APPLY_MATCH)).is_none());
        assert!(r
            .handler
            .world_command(r.conn(2), &apply_match(102, 1, Title::Pes2011))
            .is_some());
        assert!(r
            .handler
            .answer(&apply_match(102, 1, Title::Pes2011))
            .is_none());
        // PES 2011 has no versus commands.
        assert!(request(
            &PlayerSettings::default(),
            &who(Title::Pes2011, 2, r.reds),
            &msg(APPLY_VERSUS)
        )
        .is_none());
    }

    #[test]
    fn replies_are_stamped_with_the_request_they_answer() {
        let r = rig(Title::Pes2012);
        let mut parked = pes_runtime::Parked::new();
        parked.park(APPLY_MATCH, 41);
        parked.park(WATCH_MATCH, 7);
        let settled = Message::MemberChallenge(Notice::Settled {
            view: View {
                id: 1,
                kind: Kind::Match,
                group: r.reds,
                group_name: String::new(),
                scope: 0,
                token: 102,
                room: 1,
                team: 0,
                from: ProfileId(2),
                to: Some(ProfileId(3)),
            },
            result: Ok(()),
        });
        assert_eq!(r.handler.correlation(&parked, &settled), 41);
        let incoming = Message::MemberChallenge(Notice::Incoming(View {
            id: 1,
            kind: Kind::Match,
            group: r.reds,
            group_name: String::new(),
            scope: 0,
            token: 102,
            room: 1,
            team: 0,
            from: ProfileId(2),
            to: Some(ProfileId(3)),
        }));
        assert_eq!(r.handler.correlation(&parked, &incoming), 7);
    }

    fn apply_versus(group: GroupId, room: i64, team: i64) -> KvMessage {
        let mut m = msg(APPLY_VERSUS);
        m.set_num("versus_commu_id", i64::from(group.0))
            .set_num("room_id", room)
            .set_num("my_team_id", team)
            .set_num("recv_timeout", 300);
        m
    }

    #[test]
    fn a_versus_challenge_is_listed_to_other_communities_and_a_reply_pairs_them() {
        let mut r = rig(Title::Pes2012);
        // Player 4, of Blues, watches the versus list.
        let frames = r.send(4, &msg(PLAYABLE_VERSUS));
        assert_eq!(only(&frames, 4)[0].num("match_list_num"), Some(0));
        let frames = r.send(2, &apply_versus(r.reds, 77, 12));
        assert!(only(&frames, 2).is_empty(), "the apply is held");
        let list = only(&frames, 4)[0];
        assert_eq!(list.command(), Some(PLAYABLE_VERSUS));
        let entry = &list.list("match_list").unwrap()[0];
        assert_eq!(entry.num("room_id"), Some(77));
        assert_eq!(entry.num("team_id"), Some(12));
        let community = &entry.list("commu_info").unwrap()[0];
        assert_eq!(community.text("commu_name"), Some("Reds"));
        assert_eq!(community.num("commu_id"), Some(i64::from(r.reds.0)));
        assert_eq!(
            entry.list("apply_user_info").unwrap()[0].num("pid"),
            Some(2)
        );
        let id = entry.num("versusmatch_id").unwrap();

        // Player 1 is in Reds, the challenger's own community: refused.
        let mut reply = msg(REPLY_VERSUS);
        reply.set_num("versusmatch_id", id);
        let frames = r.send(1, &reply);
        assert_eq!(result(only(&frames, 1)[0]), "ERR_PLAYERNOTINCOMMU");

        let frames = r.send(4, &reply);
        assert_eq!(only(&frames, 2)[0].command(), Some(APPLY_VERSUS));
        assert_eq!(result(only(&frames, 2)[0]), "NOERR");
        let to_4 = only(&frames, 4);
        assert!(to_4
            .iter()
            .any(|m| m.command() == Some(REPLY_VERSUS) && result(m) == "NOERR"));
        for p in [2, 4] {
            let waiting = only(&frames, p)
                .into_iter()
                .find(|m| m.command() == Some(WATCH_VERSUS_WAITING))
                .expect("both sides are told who plays");
            assert_eq!(waiting.list("player_list").unwrap().len(), 2);
        }
        // The answered challenge is off the list.
        let frames = r.send(4, &msg(PLAYABLE_VERSUS));
        assert_eq!(only(&frames, 4)[0].num("match_list_num"), Some(0));
    }

    #[test]
    fn a_versus_challenge_nobody_answers_ends_in_a_timeout_and_can_be_cancelled() {
        let mut r = rig(Title::Pes2012);
        r.send(2, &apply_versus(r.reds, 77, 12));
        let frames = r.tick(1_300);
        assert_eq!(result(only(&frames, 2)[0]), "ERR_TIMEOUT");

        r.send(2, &apply_versus(r.reds, 78, 12));
        let frames = r.send(2, &msg(CANCEL_VERSUS));
        assert_eq!(only(&frames, 2)[0].command(), Some(CANCEL_VERSUS));
        assert_eq!(result(only(&frames, 2)[0]), "NOERR");
        let again = r.send(2, &msg(CANCEL_VERSUS));
        assert_eq!(result(only(&again, 2)[0]), "ERR_MATCHNOTEXIST");
        // A community the asker is not in cannot be applied for.
        let frames = r.send(2, &apply_versus(r.blues, 79, 12));
        assert_eq!(result(only(&frames, 2)[0]), "ERR_COMMUNOTEXIST");
        assert_eq!(r.title, Title::Pes2012);
    }
}
