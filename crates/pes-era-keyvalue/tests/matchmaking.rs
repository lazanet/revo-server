//! Pairing rules for the quick-match queue.
//!
//! The constraints come from a real `CMD_START_MATCHING`, in
//! `corpus/pes2021/reference/quickmatch-session.txt`. What makes these tests
//! worth having is that pairing the first two clients in the queue would look
//! correct in every manual test with one client and be wrong the moment two
//! players ask for different things.

use pes_era_keyvalue::matchmaking::{Constraints, MatchQueue};

type Mutation = Box<dyn Fn(&mut Constraints)>;

/// Exactly what the captured client asked for.
fn observed() -> Constraints {
    Constraints {
        build: String::new(),
        matching_type: "OC_QUICK".into(),
        class_type: "TEAM_A".into(),
        use_team_class_type: "TEAM_NONE".into(),
        ping_level: "PING_LEVEL_BALANCE".into(),
        rating_level: "RATING_LEVEL_NONE".into(),
        pass_level: 1,
        is_pass_level: "NO".into(),
        is_team_power_lv: "NO".into(),
        is_coach_mode: "NO".into(),
        has_guestplayer: "NO".into(),
    }
}

#[test]
fn one_player_waits() {
    let queue = MatchQueue::default();
    assert!(queue.join(1, observed()).is_none());
    assert_eq!(queue.waiting(), 1);
}

#[test]
fn two_players_who_asked_for_the_same_thing_are_paired() {
    let queue = MatchQueue::default();
    assert!(queue.join(1, observed()).is_none());

    let pairing = queue.join(2, observed()).expect("a compatible pair");
    assert_eq!(pairing.home.pid, 1, "the player who waited longest is home");
    assert_eq!(pairing.away.pid, 2);
    assert!(queue.is_empty(), "both leave the queue when paired");
}

/// The point of the whole structure. Each field is checked on its own, because
/// a pairing rule that ignores one of them passes every test that only varies
/// another.
#[test]
fn a_difference_in_any_constraint_prevents_a_pairing() {
    let cases: Vec<(&str, Mutation)> = vec![
        (
            "matching_type",
            Box::new(|c: &mut Constraints| c.matching_type = "OC_LOBBY".into()),
        ),
        (
            "class_type",
            Box::new(|c: &mut Constraints| c.class_type = "TEAM_B".into()),
        ),
        (
            "use_team_class_type",
            Box::new(|c: &mut Constraints| c.use_team_class_type = "TEAM_A".into()),
        ),
        (
            "ping_level",
            Box::new(|c: &mut Constraints| c.ping_level = "PING_LEVEL_GOOD".into()),
        ),
        (
            "rating_level",
            Box::new(|c: &mut Constraints| c.rating_level = "RATING_LEVEL_HIGH".into()),
        ),
        (
            "pass_level",
            Box::new(|c: &mut Constraints| c.pass_level = 2),
        ),
        (
            "is_pass_level",
            Box::new(|c: &mut Constraints| c.is_pass_level = "YES".into()),
        ),
        (
            "is_team_power_lv",
            Box::new(|c: &mut Constraints| c.is_team_power_lv = "YES".into()),
        ),
        (
            "is_coach_mode",
            Box::new(|c: &mut Constraints| c.is_coach_mode = "YES".into()),
        ),
        (
            "has_guestplayer",
            Box::new(|c: &mut Constraints| c.has_guestplayer = "YES".into()),
        ),
    ];

    for (field, differ) in cases {
        let queue = MatchQueue::default();
        assert!(queue.join(1, observed()).is_none());

        let mut other = observed();
        differ(&mut other);
        assert!(
            queue.join(2, other).is_none(),
            "{field} differs, so these two must not be paired",
        );
        assert_eq!(queue.waiting(), 2, "{field}: both should still be waiting");
    }
}

/// `retry_num` in the captured request says the client re-sends while it waits.
/// A queue that grew on every retry would pair a player with themselves.
#[test]
fn re_sending_while_waiting_does_not_queue_a_player_twice() {
    let queue = MatchQueue::default();
    for _ in 0..5 {
        assert!(
            queue.join(1, observed()).is_none(),
            "a player cannot match themselves"
        );
    }
    assert_eq!(queue.waiting(), 1);
}

#[test]
fn cancelling_takes_a_player_out() {
    let queue = MatchQueue::default();
    queue.join(1, observed());
    assert!(queue.leave(1));
    assert!(queue.is_empty());
    assert!(
        !queue.leave(1),
        "a second cancel reports that there was nothing to do"
    );
}

/// Whoever has waited longest is paired first, so a player cannot be starved by
/// arrivals behind them.
#[test]
fn the_longest_waiting_player_is_paired_first() {
    let queue = MatchQueue::default();
    queue.join(1, observed());
    queue.join(2, observed());
    // 1 and 2 pair immediately; 3 and 4 then pair with each other.
    queue.join(3, observed());
    let pairing = queue.join(4, observed()).expect("a second pair");
    assert_eq!(pairing.home.pid, 3);
    assert_eq!(pairing.away.pid, 4);
}

/// The NAT type arrives on a different command, before the search starts.
#[test]
fn a_nat_type_reported_earlier_is_carried_into_the_pairing() {
    let queue = MatchQueue::default();
    queue.note_nat_type(1, 1);
    queue.note_nat_type(2, 3);
    queue.join(1, observed());

    let pairing = queue.join(2, observed()).expect("a pair");
    assert_eq!(pairing.home.nat_type, Some(1));
    assert_eq!(pairing.away.nat_type, Some(3));
}

/// The queue driven the way a client drives it: through decoded messages, on
/// two separate profiles, because the two players being paired arrive on
/// different connections. A queue that worked only through its own API would
/// pass every test above and still never pair anyone in the server.
mod through_the_handler {
    use pes_era_keyvalue::matchmaking::MatchQueue;
    use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
    use pes_proto::{KvMessage, Title};

    /// A `CMD_START_MATCHING` carrying exactly the captured constraints.
    fn start_matching(pid: i64) -> KvMessage {
        let mut msg = KvMessage::default();
        msg.set_text("msg", "CMD_START_MATCHING");
        msg.set_text("svrtype", "MENU");
        msg.set_num("pid", pid);
        msg.set_text("matching_type", "OC_QUICK");
        msg.set_text("class_type", "TEAM_A");
        msg.set_text("use_team_class_type", "TEAM_NONE");
        msg.set_text("ping_level", "PING_LEVEL_BALANCE");
        msg.set_text("rating_level", "RATING_LEVEL_NONE");
        msg.set_num("pass_level", 1);
        msg.set_text("is_pass_level", "NO");
        msg.set_text("is_team_power_lv", "NO");
        msg.set_text("is_coach_mode", "NO");
        msg.set_text("has_guestplayer", "NO");
        msg
    }

    fn config(queue: &MatchQueue) -> Pes2021Config {
        Pes2021Config {
            queue: queue.clone(),
            ..Pes2021Config::default()
        }
    }

    /// A connection logged in as the player whose `pid` is `pid`: the queue
    /// acts for the connection's own player, never for the `pid` a request
    /// names.
    fn logged_in(queue: &MatchQueue, pid: i64) -> pes_era_keyvalue::pes2021::Pes2021Profile {
        let client = profile(Title::Pes2021, &config(queue));
        let mut login = KvMessage::default();
        login.set_text("msg", "CMD_LOGIN").set_num("rqid", 1);
        login.set_text(
            "username",
            &format!("{:x}", 0x0110_0001_0000_0000u64 | pid as u64),
        );
        assert_eq!(client.answer(&login).text("result"), Some("NOERR"));
        client
    }

    #[test]
    fn two_clients_on_separate_connections_are_paired() {
        let queue = MatchQueue::default();
        let one = logged_in(&queue, 111);
        let two = logged_in(&queue, 222);

        assert_eq!(
            one.answer(&start_matching(111)).text("result"),
            Some("NOERR")
        );
        assert_eq!(queue.waiting(), 1, "the first client waits");

        assert_eq!(
            two.answer(&start_matching(222)).text("result"),
            Some("NOERR")
        );
        assert!(queue.is_empty(), "the second client pairs with the first");
    }

    /// Cancelling has to reach the queue, or the next arrival is paired with
    /// somebody who has stopped searching and never answers.
    #[test]
    fn cancelling_reaches_the_queue() {
        let queue = MatchQueue::default();
        let client = logged_in(&queue, 111);

        client.answer(&start_matching(111));
        assert_eq!(queue.waiting(), 1);

        let mut cancel = KvMessage::default();
        cancel.set_text("msg", "CMD_CANCEL_MATCHING");
        cancel.set_text("svrtype", "MENU");
        cancel.set_num("pid", 111);
        client.answer(&cancel);
        assert!(queue.is_empty(), "a cancelled search leaves the queue");
    }

    /// The client re-sends while it waits; the server must still answer every
    /// one of them, and must not queue the player twice.
    #[test]
    fn a_retrying_client_is_answered_every_time_and_queued_once() {
        let queue = MatchQueue::default();
        let client = logged_in(&queue, 111);

        for _ in 0..4 {
            assert_eq!(
                client.answer(&start_matching(111)).text("result"),
                Some("NOERR"),
                "a retry must never go unanswered",
            );
        }
        assert_eq!(queue.waiting(), 1);
    }
}

/// PES 2017 and PES 2021 speak the same protocol and reach the same listener,
/// and two players on different titles cannot play each other. The queue must
/// not pair them.
///
/// This does not yet bite on real traffic, because `CMD_START_MATCHING` carries
/// no version - the separation a deployment can rely on today is a listener per
/// title. The rule is here so that the queue cannot cross builds the moment a
/// build is known, rather than being something to remember later.
#[test]
fn players_on_different_builds_are_never_paired() {
    let queue = MatchQueue::default();

    let mut pes17 = observed();
    pes17.build = "1.04.01".into();
    let mut pes21 = observed();
    pes21.build = "1.07.02".into();

    assert!(queue.join(1, pes17).is_none());
    assert!(
        queue.join(2, pes21).is_none(),
        "a 2017 player and a 2021 player must not be paired",
    );
    assert_eq!(queue.waiting(), 2);
}

/// A pairing survives the join that made it and is collected by each player's
/// own `CMD_WATCH_MATCHING` poll.
///
/// This is the whole delivery mechanism, and it needs no cross-connection
/// routing: both generations' schemas list `CMD_WATCH_MATCHING` under what the
/// client *sends*, so a searching client asks for its opponent rather than
/// waiting to be told.
#[test]
fn each_player_collects_its_own_half_of_the_pairing() {
    let queue = MatchQueue::default();
    assert!(
        queue.join(7, Constraints::default()).is_none(),
        "nobody to pair with yet"
    );
    assert!(queue.collect_pairing(7).is_none(), "still searching");

    assert!(
        queue.join(8, Constraints::default()).is_some(),
        "8 pairs with 7"
    );

    for pid in [7, 8] {
        let pairing = queue
            .collect_pairing(pid)
            .expect("a pairing waits for this player");
        let message = pairing.announce();
        let members = message.list("member").expect("both players are listed");
        assert_eq!(members.len(), 2);
        // One owner, the same whoever receives it: the client's handler reads
        // the owner from the list rather than assuming it is the recipient.
        let owner = members
            .iter()
            .position(|m| m.text("is_owner") == Some("YES"));
        assert_eq!(
            owner,
            Some(0),
            "the player who waited longest owns the session"
        );
    }
}

/// Collecting removes it, because the client polls until it is answered and
/// answering twice would start the match twice.
#[test]
fn a_pairing_is_delivered_once_per_player() {
    let queue = MatchQueue::default();
    queue.join(7, Constraints::default());
    queue.join(8, Constraints::default());

    assert!(
        queue.collect_pairing(7).is_some(),
        "the first poll takes it"
    );
    assert!(
        queue.collect_pairing(7).is_none(),
        "a later poll is back to still-searching"
    );
    assert!(
        queue.collect_pairing(8).is_some(),
        "the other half is untouched by that"
    );
}

/// A player who cancels after being paired must not be sent into the match on a
/// later poll.
#[test]
fn cancelling_drops_a_pairing_already_made() {
    let queue = MatchQueue::default();
    queue.join(7, Constraints::default());
    queue.join(8, Constraints::default());

    queue.leave(7);
    assert!(
        queue.collect_pairing(7).is_none(),
        "7 left and collects nothing"
    );
}

/// PES 2013 enters and leaves a quick match through its own commands, and
/// collects the introduction through its own poll, but the queue is the shared
/// one: two players on two connections have to find each other.
#[test]
fn pes2013_pairs_through_its_own_commands() {
    use pes_era_keyvalue::menu::MenuHandler;
    use pes_era_keyvalue::pairing::{
        CANCEL_QUICKMATCH_NTL, MATCHING_CONDITION, START_QUICKMATCH_NTL,
    };
    use pes_era_keyvalue::service::ContextHandler;
    use pes_proto::kv::KvMessage;

    let ask = |command: &str, pid: i64| {
        let mut m = KvMessage::new();
        m.set_text("msg", command)
            .set_num("rqid", 1)
            .set_num("pid", pid);
        m
    };
    let queue = pes_era_keyvalue::matchmaking::MatchQueue::default();
    // Two handlers, as two connections would have, sharing one queue.
    let alice = MenuHandler::default().with_match_queue(queue.clone());
    let bob = MenuHandler::default().with_match_queue(queue.clone());

    alice
        .answer(&ask(START_QUICKMATCH_NTL, 7))
        .expect("the search is acknowledged");
    let waiting = alice.answer(&ask(MATCHING_CONDITION, 7)).expect("answered");
    assert!(waiting.list("member").is_none(), "nobody to introduce yet");

    bob.answer(&ask(START_QUICKMATCH_NTL, 8))
        .expect("the search is acknowledged");

    let paired = alice.answer(&ask(MATCHING_CONDITION, 7)).expect("answered");
    let members = paired.list("member").expect("both players are introduced");
    assert_eq!(members.len(), 2);
    assert_eq!(paired.num("player_num"), Some(2));
    assert_eq!(
        members[0].text("is_owner"),
        Some("1"),
        "the recipient owns the session"
    );
    assert_eq!(members[0].num("pid"), Some(7));
    assert_eq!(members[1].num("pid"), Some(8));

    // And cancelling takes a player out again.
    bob.answer(&ask(START_QUICKMATCH_NTL, 9))
        .expect("acknowledged");
    bob.answer(&ask(CANCEL_QUICKMATCH_NTL, 9))
        .expect("acknowledged");
    assert!(queue.is_empty(), "a cancelled search leaves nobody waiting");
}

/// The PES 2013 member record is the client's own field table, name for name
/// and type for type.
///
/// An earlier version of this asserted five of these were *absent*, because
/// nothing had established their type. Reading the two shared codecs did
/// establish it, so they are sent now, and the assertion is inverted rather
/// than deleted: the record must not drift away from the table again.
#[test]
fn the_pes2013_member_record_matches_the_clients_field_table() {
    use pes_era_keyvalue::matchmaking::{Constraints, MatchQueue};

    let queue = MatchQueue::default();
    queue.join(7, Constraints::default());
    let pairing = queue.join(8, Constraints::default()).expect("paired");
    let members = pairing.announce_2013(7);
    let member = &members.list("member").expect("a list")[0];

    // MSG_QUICK_MATCH_MEMBER_REPLY's table, from
    // corpus/pes2013/reference/field-tables-from-codecs.txt. `true` is text,
    // which the client reads with a string reader; `false` is a number.
    let table = [
        ("area", false),
        ("country", false),
        ("det_ip", false),
        ("det_port", false),
        ("ex_ip", true),
        ("ex_port", false),
        ("has_guestplayer", true),
        ("in_ip", true),
        ("in_port", false),
        ("is_begin", true),
        ("is_leader", true),
        ("is_owner", true),
        ("is_restricted", true),
        ("manner", true),
        ("matching_order", false),
        ("ml_base_team_id", false),
        ("ml_rating", false),
        ("ml_team_name", true),
        ("ml_team_type", true),
        ("name", true),
        ("nickname_id", false),
        ("pid", false),
        ("ping_result", false),
        ("rating", false),
        ("result", true),
        ("side", true),
        ("team_power", false),
    ];
    for (field, is_text) in table {
        let value = member
            .get(field)
            .unwrap_or_else(|| panic!("{field} is in the table"));
        assert_eq!(
            matches!(value, pes_proto::kv::KvValue::Text(_)),
            is_text,
            "{field} must match the client's own type code",
        );
    }

    // Nothing beyond the table: a field the client has no name for is at best
    // ignored and at worst read as something else.
    let names: Vec<&str> = table.iter().map(|(f, _)| *f).collect();
    for (field, _) in member.iter() {
        assert!(
            names.contains(&field),
            "{field} is not in the client's table"
        );
    }
}

/// A handler that answers a command the service never routes to it is silent in
/// exactly the way this protocol cannot diagnose.
///
/// The PES 2013 matchmaking arms were written, tested and deployed while all
/// three commands were missing from `MENU_COMMANDS`, so the service refused
/// them before the handler ever saw one. The tests passed because they called
/// `answer` directly, which is the wrong seam: it is the declared list, not the
/// match arm, that decides whether a client gets a reply.
#[test]
fn every_matchmaking_command_the_handler_answers_is_also_declared() {
    use pes_era_keyvalue::menu::{MenuHandler, MENU_COMMANDS};
    use pes_era_keyvalue::pairing::{
        CANCEL_QUICKMATCH_NTL, MATCHING_CONDITION, START_QUICKMATCH_NTL,
    };
    use pes_era_keyvalue::service::ContextHandler;
    use pes_proto::kv::KvMessage;

    let handler = MenuHandler::default();
    for command in [
        START_QUICKMATCH_NTL,
        CANCEL_QUICKMATCH_NTL,
        MATCHING_CONDITION,
    ] {
        assert!(
            MENU_COMMANDS.contains(&command),
            "{command} is answered by the handler but not declared, so the service refuses it",
        );
        assert!(
            handler.commands().contains(&command),
            "{command} must be reachable through the handler's own declaration",
        );
        let mut request = KvMessage::new();
        request
            .set_text("msg", command)
            .set_num("rqid", 1)
            .set_num("pid", 7);
        assert!(
            handler.answer(&request).is_some(),
            "{command} must be answered"
        );
    }
}
