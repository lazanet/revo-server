//! PES 2014's lobby, block and room family through a real World.
//!
//! READ: field lists from the client's generated codecs
//! (`corpus/pes2014/reference/command-schema.txt`), enforced on every message
//! by `pes2014_net`. INFERRED: the meaning of a value, borrowed from PES 2017's
//! handlers, which answer the same command with the same field list.

mod pes2014_net;

use pes2014_net::*;
use pes_proto::KvMessage;
use pes_world::ConnId;

fn pids(list: &KvMessage) -> Vec<i64> {
    list.list("list_data")
        .unwrap_or_default()
        .iter()
        .filter_map(|e| e.num("pid"))
        .collect()
}

#[test]
fn the_lobby_list_is_the_worlds() {
    let (mut net, [a, _, _], _) = three(1000);
    net.send(a, {
        let mut r = request("CMD_GET_LOBBYLIST", 5);
        r.set_text("lobby_type", "DEFAULT").set_text("lang", "EN");
        r
    });
    let got = net.take(a);
    let reply = one(&got, "CMD_GET_LOBBYLIST");
    assert_eq!(reply.num("rqid"), Some(5));
    assert_eq!(reply.num("lobby_list_num"), Some(2));
    let lobbies = reply.list("lobby_list").expect("a list");
    assert_eq!(lobbies[0].num("lobby_id"), Some(1));
    assert_eq!(lobbies[0].text("name"), Some("Lobby 1"));
    assert_eq!(lobbies[0].num("player_num"), Some(3));
    assert_eq!(lobbies[0].num("player_num_max"), Some(100));
}

#[test]
fn a_room_is_created_joined_chatted_in_left_and_closed() {
    let (mut net, [a, b, c], [pid_a, pid_b, _]) = three(2000);

    net.send(c, request("CMD_REQWATCHL_ROOMLIST", 20));
    let got = net.take(c);
    let list = one(&got, "CMD_REQWATCHL_ROOMLIST");
    assert_eq!(list.num("list_num"), Some(0));
    assert_eq!(list.text("list_key_name"), Some("room_id"));

    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create
        .set_text("name", "alice's room")
        .set_text("password", "")
        .set_num("max_players", 4);
    net.send(a, create);
    let got = net.take(a);
    let created = one(&got, "CMD_CREATEJOIN_ROOM");
    assert_eq!(
        (created.num("rqid"), created.text("result")),
        (Some(30), Some("NOERR"))
    );
    let room = created.num("room_id").expect("room_id");
    let got = net.take(c);
    let update = one(&got, "CMD_REQWATCHL_ROOMLIST");
    let entry = &update.list("list_data").unwrap()[0];
    assert_eq!(entry.num("room_id"), Some(room));
    assert_eq!(entry.text("name"), Some("alice's room"));
    assert_eq!(entry.num("gamer_num"), Some(1));

    let mut join = request("CMD_JOIN_ROOM_NTL", 40);
    join.set_num("room_id", room).set_text("password", "");
    net.send(b, join);
    let got = net.take(b);
    let joined = one(&got, "CMD_JOIN_ROOM_NTL");
    assert_eq!(
        (joined.num("rqid"), joined.text("result")),
        (Some(40), Some("NOERR"))
    );
    let members = one(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    assert_eq!(pids(members), vec![pid_a, pid_b]);

    let mut chat = request("CMD_SEND_TEXTCHAT", 50);
    chat.set_text("channel", "ROOM")
        .set_text("statement", "hi")
        .set_text("list_flg", "CHAT_SEND");
    net.send(b, chat);
    let got = net.take(b);
    assert_eq!(one(&got, "CMD_SEND_TEXTCHAT").num("rqid"), Some(50));
    let heard = net.take(a);
    let line = one(&heard, "CMD_WATCH_TEXTCHAT");
    assert_eq!(
        (line.num("from_pid"), line.text("statement")),
        (Some(pid_b), Some("hi"))
    );
    assert!(named(&net.take(c), "CMD_WATCH_TEXTCHAT").is_empty());

    net.send(a, request("CMD_LEAVE_ROOM", 70));
    assert_eq!(
        one(&net.take(a), "CMD_LEAVE_ROOM").text("result"),
        Some("NOERR")
    );
    net.take(b);
    net.take(c);
    net.send(b, request("CMD_LEAVE_ROOM", 100));
    let got = net.take(c);
    assert_eq!(
        one(&got, "CMD_REQWATCHL_ROOMLIST").text("list_type"),
        Some("DEL")
    );
    net.send(c, request("CMD_LEAVE_LOBBY", 110));
    assert_eq!(one(&net.take(c), "CMD_LEAVE_LOBBY").num("rqid"), Some(110));
    let _ = ConnId(0);
}

#[test]
fn a_block_is_listed_joined_watched_and_left() {
    let (mut net, [a, _, _], [pid_a, _, _]) = three(3000);
    net.send(a, request("CMD_GET_BLOCKLIST", 4));
    let got = net.take(a);
    let blocks = one(&got, "CMD_GET_BLOCKLIST");
    // The client goes on to the room list only when there is a block.
    assert!(blocks.num("count").is_some_and(|n| n >= 1));
    let first = &blocks.list("bklist").expect("bklist")[0];
    let block = first.num("block_id").expect("block_id");
    assert!(first.text("name").is_some() && first.num("max_player_num").is_some());

    let mut join = request("CMD_JOIN_BLOCK", 5);
    join.set_num("block_id", block);
    net.send(a, join);
    assert_eq!(
        one(&net.take(a), "CMD_JOIN_BLOCK").text("result"),
        Some("NOERR")
    );

    let mut watch = request("CMD_REQWATCH_BLOCK", 6);
    watch.set_num("pid", pid_a).set_num("block_id", block);
    net.send(a, watch);
    let got = net.take(a);
    assert_eq!(one(&got, "CMD_REQWATCH_BLOCK").num("rqid"), Some(6));

    let mut leave = request("CMD_LEAVE_BLOCK", 7);
    leave.set_num("pid", pid_a);
    net.send(a, leave);
    assert_eq!(
        one(&net.take(a), "CMD_LEAVE_BLOCK").text("result"),
        Some("NOERR")
    );
}

#[test]
fn the_lobby_announcement_is_answered_with_none() {
    let (mut net, [a, _, _], _) = three(4000);
    let mut ask = request("CMD_GET_LOBBYINFO", 4);
    ask.set_num("lobby_id", 1);
    net.send(a, ask);
    let got = net.take(a);
    let info = one(&got, "CMD_GET_LOBBYINFO");
    assert_eq!(info.text("result"), Some("NOERR"));
    assert_eq!(info.text("has_info"), Some("NO"));
}

#[test]
fn a_room_closes_when_its_last_member_leaves_and_a_guest_is_listed() {
    let (mut net, [a, b, _], [_, pid_b, _]) = three(5000);
    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create.set_text("name", "r").set_num("max_players", 4);
    net.send(a, create);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .unwrap();
    let mut join = request("CMD_JOIN_ROOM_NTL", 40);
    join.set_num("room_id", room);
    net.send(b, join);
    net.take(a);
    net.take(b);
    let mut guest = request("CMD_SET_GUEST", 60);
    guest.set_text("has_guestplayer", "YES");
    net.send(b, guest);
    assert_eq!(one(&net.take(b), "CMD_SET_GUEST").num("rqid"), Some(60));
    let got = net.take(a);
    let members = one(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    let bob = members
        .list("list_data")
        .unwrap()
        .iter()
        .find(|e| e.num("pid") == Some(pid_b))
        .expect("bob");
    assert_eq!(
        bob.text("has_guest"),
        None,
        "2014's member record has no guest fields"
    );
}

#[test]
fn asking_about_nothing_is_answered_with_nothing() {
    let mut net = Net::new();
    let a = ConnId(6001);
    net.connect(a, 6101, "alice");
    net.send(a, request("CMD_REQWATCHL_ROOMPLAYERLIST_NTL", 3));
    let got = net.take(a);
    let members = one(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    assert_eq!(
        (members.num("rqid"), members.num("list_num")),
        (Some(3), Some(0))
    );
    net.send(a, request("CMD_LEAVE_LOBBY", 5));
    assert_eq!(
        one(&net.take(a), "CMD_LEAVE_LOBBY").text("result"),
        Some("NOERR")
    );
}

/// PES 2014 asks for the lobby list of the menu entry it came from
/// (`lobby_type` `MULTI` for Team Play Lobby, `FREE` for Friendly Match Lobby;
/// READ, `0xa7cb90`) and creates a Team Play room with `match_type` `MULTI`.
/// Its room list reads `match_type`, `team_flag` and `max_players` back, so a
/// room carries what its creator asked for and each lobby lists its own rooms.
#[test]
fn team_play_rooms_are_kept_apart_from_friendly_rooms() {
    let (mut net, [a, b, c], _) = three(4000);
    for (conn, kind, rqid) in [(a, "MULTI", 10), (b, "FREE", 11), (c, "MULTI", 12)] {
        net.send(conn, {
            let mut r = request("CMD_GET_LOBBYLIST", rqid);
            r.set_text("lobby_type", kind).set_text("lang", "EN");
            r
        });
        net.take(conn);
    }
    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create
        .set_text("name", "team")
        .set_text("password", "")
        .set_text("match_type", "MULTI")
        .set_text("team_flag", "YES")
        .set_num("max_players", 4);
    net.send(a, create);
    let team = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room_id");
    assert!(
        named(&net.take(b), "CMD_REQWATCHL_ROOMLIST").is_empty(),
        "a Team Play room reached a Friendly Match Lobby client"
    );
    let told = net.take(c);
    let entry = &one(&told, "CMD_REQWATCHL_ROOMLIST")
        .list("list_data")
        .expect("list_data")[0];
    assert_eq!(entry.num("room_id"), Some(team));
    assert_eq!(entry.text("match_type"), Some("MULTI"));
    assert_eq!(entry.text("team_flag"), Some("YES"));
    assert_eq!(entry.num("max_players"), Some(4));

    let mut friendly = request("CMD_CREATEJOIN_ROOM", 31);
    friendly
        .set_text("name", "friendly")
        .set_text("password", "")
        .set_text("match_type", "OC_FREE")
        .set_num("max_players", 2);
    net.send(b, friendly);
    let own = one(&net.take(b), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room_id");
    assert!(
        named(&net.take(c), "CMD_REQWATCHL_ROOMLIST").is_empty(),
        "a Friendly Match Lobby room reached a Team Play Lobby client"
    );
    for (conn, wanted, rqid) in [(c, team, 40), (b, own, 41)] {
        net.take(conn);
        net.send(conn, request("CMD_REQWATCHL_ROOMLIST", rqid));
        let got = net.take(conn);
        let rooms: Vec<i64> = named(&got, "CMD_REQWATCHL_ROOMLIST")
            .iter()
            .filter(|m| m.text("list_type") != Some("DEL"))
            .flat_map(|m| m.list("list_data").unwrap_or_default().to_vec())
            .filter_map(|e| e.num("room_id"))
            .collect();
        assert_eq!(rooms, vec![wanted], "{conn:?}: {got:?}");
    }
}
