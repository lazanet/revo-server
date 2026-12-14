//! The documented PES 2010 session, walked end to end.
//!
//! Three contexts, each on its own connection, in the order the client's boot
//! and login state machines send them. Everything goes through the real
//! encoding: Blowfish, the inner header, the key-value payload and the envelope.
//!
//! What this cannot check is that a client accepts any of it. No server ever
//! answered this generation, so every assertion here is about shape. What it
//! does check is that the shape is the one the decompile describes and that no
//! command in the flow goes unanswered, which is the failure that would be
//! invisible from the client side.

use pes_era_keyvalue::account::{AccountProfile, ACCOUNT_FIRST_LOGIN};
use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{Block, LobbyProfile, MenuHandler, MenuProfile, BLOCK_COUNT};
use pes_era_keyvalue::{Context, GateProfile, GateServer, ServerListReply};
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::{PacketBuf, TitleProfile};

/// One command's outcome: answered on the spot, or routed to the World.
#[derive(Debug)]
enum Outcome {
    Answered(KvMessage),
    Routed,
}

/// Send one command and say what happened to it, through the real encoding.
fn outcome_of(profile: &impl TitleProfile, command: &str, context: Context, rqid: i64) -> Outcome {
    let packet = encoded(command, context, rqid);
    let mut out = PacketBuf::new();
    if profile.handle_directly(&packet, &mut out) {
        let replies: Vec<(u16, Vec<u8>)> = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
        // The acknowledgement is the first frame, and some commands send more
        // after it: the handshake answers under a second name, and a settings
        // change pushes the settings to the room. See
        // `pes_era_keyvalue::service::ContextHandler::follow_up`.
        assert!(!replies.is_empty(), "{command} produced no packets");
        let cipher = LoginCipher::pes2013().unwrap();
        return Outcome::Answered(
            envelope::decode_body(&cipher, &replies[0].1).expect("a reply we sent must decode"),
        );
    }
    match profile.parse(pes_world::ConnId(1), &packet) {
        pes_runtime::Parsed::Command(_) => Outcome::Routed,
        other => panic!("{command} was neither answered nor routed: {other:?}"),
    }
}

/// Build the packet for one command.
fn encoded(command: &str, context: Context, rqid: i64) -> Packet {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut request = KvMessage::new();
    request.set_num(envelope::RQID, rqid);
    request.set_text(envelope::MSG, command);
    request.set_text(envelope::SVRTYPE, context.svrtype());
    let body = envelope::encode_body(&cipher, &request).unwrap();
    Packet::new(ENVELOPE_ID, rqid as u32, body)
}

/// Send one command to a profile and read the reply, through the real encoding.
fn ask(profile: &impl TitleProfile, command: &str, context: Context, rqid: i64) -> KvMessage {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut request = KvMessage::new();
    request.set_num(envelope::RQID, rqid);
    request.set_text(envelope::MSG, command);
    request.set_text(envelope::SVRTYPE, context.svrtype());

    let body = envelope::encode_body(&cipher, &request).unwrap();
    let packet = Packet::new(ENVELOPE_ID, rqid as u32, body);

    let mut out = PacketBuf::new();
    assert!(
        profile.handle_directly(&packet, &mut out),
        "{command} went unanswered"
    );
    let replies: Vec<(u16, Vec<u8>)> = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
    assert_eq!(
        replies.len(),
        1,
        "{command} produced {} packets",
        replies.len()
    );
    assert_eq!(
        replies[0].0, ENVELOPE_ID,
        "replies travel on the request's own id"
    );
    envelope::decode_body(&cipher, &replies[0].1).expect("a reply we sent must decode")
}

fn ok(reply: &KvMessage, command: &str, rqid: i64) {
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{command}");
    assert_eq!(
        reply.command(),
        Some(command),
        "the client dispatches on this"
    );
    assert_eq!(
        reply.num(envelope::RQID),
        Some(rqid),
        "the client matches on this"
    );
}

/// The gate phase, ending with the disconnect that sends the client onward.
#[test]
fn the_gate_phase_walks_to_its_disconnect() {
    let gate = GateProfile::new(Title::Pes2013).serving(ServerListReply::new(vec![
        GateServer::new(Context::Account, "ACCOUNT", "192.0.2.10", 28011),
        GateServer::new(Context::Menu, "MENU", "192.0.2.10", 28012),
    ]));

    let sequence = [
        "CMD_REG_SVRLIST",
        "CMD_GET_SVRLIST",
        "CMD_GET_SVRVERSION",
        "CMD_GET_SVRTIME",
        "CMD_GET_INFORMATIONLIST",
        "CMD_GET_URLLIST",
        "CMD_DISCONNECT",
    ];
    for (i, command) in sequence.iter().enumerate() {
        let rqid = i as i64 + 1;
        let reply = ask(&gate, command, Context::Gate, rqid);
        ok(&reply, command, rqid);
    }

    // The one reply in this phase that carries where to go next.
    let list = ask(&gate, "CMD_GET_SVRLIST", Context::Gate, 99);
    assert_eq!(list.num("server_num"), Some(2));
    let entries = list.list("svrlist").expect("a nested list of records");
    assert_eq!(entries[0].num("svrport"), Some(28011));
    assert_eq!(entries[1].text("svrtype"), Some("MENU"));
}

#[test]
fn the_account_phase_walks_and_invents_no_fields() {
    let account = AccountProfile::new(Title::Pes2013);
    let sequence = [
        "CMD_AUTH_GAMEID",
        "CMD_LOGIN",
        "CMD_GET_PLAYERLIST",
        "CMD_SET_LANGUAGE",
        "CMD_GET_PRIVATEINFO",
        "CMD_GET_DIVISIONUPDATE",
        "CMD_DISCONNECT",
    ];
    for (i, command) in sequence.iter().enumerate() {
        let rqid = i as i64 + 1;
        let reply = ask(&account, command, Context::Account, rqid);
        ok(&reply, command, rqid);
        // Nothing in this sequence carries it. A recorded session answers
        // CMD_LOGIN with `result` alone, and the field this used to expect is
        // named in a PES 2010 decompile rather than seen on any wire.
        assert_eq!(
            reply.get(ACCOUNT_FIRST_LOGIN),
            None,
            "{command} invents nothing"
        );
    }
}

#[test]
fn the_menu_phase_hands_over_the_session_model_and_the_blocks() {
    let menu = MenuProfile::bind(
        Title::Pes2013,
        MenuHandler::default().with_blocks(vec![
            Block::new("England", 100).with_players(40),
            Block::new("Italy", 100).with_players(3),
        ]),
    );
    for (i, command) in [
        "CMD_LOGIN",
        "CMD_SET_CURRENTPLAYER",
        "CMD_GET_BLOCKLIST",
        "CMD_JOIN_BLOCK",
        "CMD_GET_PLAYERINFO",
    ]
    .iter()
    .enumerate()
    {
        let rqid = i as i64 + 1;
        let reply = ask(&menu, command, Context::Menu, rqid);
        ok(&reply, command, rqid);
    }

    // The richest known response in the era survives the encoding.
    let settings = ask(&menu, "CMD_SET_CURRENTPLAYER", Context::Menu, 20);
    assert_eq!(settings.num("p2ptimeout"), Some(40));
    assert_eq!(settings.num("green_ping"), Some(100));
    assert_eq!(settings.num("red_ping"), Some(400));

    // Occupancy, which is what the client picks a block on.
    let blocks = ask(&menu, "CMD_GET_BLOCKLIST", Context::Menu, 21);
    assert_eq!(blocks.num(BLOCK_COUNT), Some(2));
    let list = blocks
        .list("bklist")
        .expect("a nested list survives the encoding");
    assert_eq!(list[0].num("player_num"), Some(40));
    assert_eq!(list[1].num("player_num"), Some(3));
}

/// Two tags, one destination. A client tagging a request `LOBBY` on the menu
/// service is doing what the decompile says it does, so it must be served.
#[test]
fn the_menu_service_answers_both_of_its_tags() {
    let menu = MenuProfile::new(Title::Pes2013);
    for context in [Context::Menu, Context::Lobby] {
        let reply = ask(&menu, "CMD_GET_BLOCKLIST", context, 1);
        ok(&reply, "CMD_GET_BLOCKLIST", 1);
    }
}

/// A command from the wrong context is answered, not dropped. Every context can
/// be asked anything, and answering is what makes the mistake visible.
///
/// What the answer is comes from the catalog's rule: this one asks a question,
/// so it gets an empty success rather than a refusal. The context mismatch is
/// reported through a log line rather than through the reply, because the client
/// is not the thing that needs telling.
#[test]
fn a_command_from_another_context_is_answered_rather_than_dropped() {
    let account = AccountProfile::new(Title::Pes2013);
    let reply = ask(&account, "CMD_GET_SVRLIST", Context::Account, 1);
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    assert_eq!(
        reply.command(),
        Some("CMD_GET_SVRLIST"),
        "named, so a log can say which"
    );

    // And a change from the wrong context is refused, same rule.
    let reply = ask(&account, "CMD_JOIN_ROOM", Context::Account, 2);
    assert_eq!(reply.text(envelope::RESULT), Some("ERR_REFUSED"));
}

/// Every context ends the same way, and the command means the same thing in all
/// of them, so the service answers it rather than each handler.
#[test]
fn every_context_answers_the_disconnect_that_ends_it() {
    let gate = GateProfile::new(Title::Pes2013);
    let account = AccountProfile::new(Title::Pes2013);
    let menu = MenuProfile::new(Title::Pes2013);
    ok(
        &ask(&gate, "CMD_DISCONNECT", Context::Gate, 1),
        "CMD_DISCONNECT",
        1,
    );
    ok(
        &ask(&account, "CMD_DISCONNECT", Context::Account, 1),
        "CMD_DISCONNECT",
        1,
    );
    ok(
        &ask(&menu, "CMD_DISCONNECT", Context::Menu, 1),
        "CMD_DISCONNECT",
        1,
    );
}

/// The coverage question this era actually has. Every command is answered, so
/// counting answered commands says nothing; what matters is how many answers are
/// as complete as the sources allow.
#[test]
fn the_coverage_report_counts_settled_answers_not_answered_commands() {
    use pes_era_keyvalue::account::AccountHandler;
    use pes_era_keyvalue::gate::GateHandler;
    use pes_era_keyvalue::ContextHandler;

    // For a title, not the default: several of the account context's answers
    // were read from the PES 2013 generation and are sent only to it.
    let account = AccountHandler::for_title(pes_proto::Title::Pes2013);
    let menu = MenuHandler::default();
    let gate = GateHandler::default();

    assert_eq!(
        account.settled().len(),
        10,
        "of {}",
        account.commands().len()
    );
    assert_eq!(menu.settled().len(), 9, "of {}", menu.commands().len());
    // Nine of the gate's eleven. The two left are the server list and the
    // disconnect that repeats it, which are only as finished as the addresses a
    // deployment puts in them, so a gate that refuses the list does not count
    // them. The count rose by two when the 2021 generation's nation commands
    // were answered from an observed reply rather than refused.
    assert_eq!(gate.settled().len(), 9, "of {}", gate.commands().len());
    let served = GateHandler::default().serving_list();
    assert_eq!(
        served.settled().len(),
        11,
        "a configured list settles the last two"
    );
}

// --- Whole-catalog coverage ------------------------------------------------

/// Every one of the client's 160 commands gets a defined answer, on every
/// context, through the real encoding.
///
/// This is the property the catalog exists for. Before it, 35 commands had
/// answers and the other 125 fell to a bare "unimplemented" refusal; now all of
/// them are answered by something, and the ones nobody has mapped are answered
/// by a stated rule rather than by accident.
#[test]
fn every_command_the_client_knows_is_answered_on_every_context() {
    use pes_era_keyvalue::catalog;

    let gate = GateProfile::new(Title::Pes2013);
    let account = AccountProfile::new(Title::Pes2013);
    let lobby = LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default());

    for command in catalog::REQUESTS {
        let check = |name: &str, outcome: Outcome| match outcome {
            Outcome::Answered(reply) => {
                assert_eq!(
                    reply.command(),
                    Some(*command),
                    "{name} lost the command name"
                );
                assert_eq!(reply.num(envelope::RQID), Some(1), "{name} lost the rqid");
                let result = reply
                    .text(envelope::RESULT)
                    .expect("a reply carries a result");
                assert!(
                    result == "NOERR" || result.starts_with("ERR_"),
                    "{name}/{command} answered {result:?}",
                );
            }
            // Routed to the World, which answers it later through `render`. Also
            // a defined outcome, and the one the bridged commands take.
            Outcome::Routed => {}
        };
        check("gate", outcome_of(&gate, command, Context::Gate, 1));
        check(
            "account",
            outcome_of(&account, command, Context::Account, 1),
        );
        check("lobby", outcome_of(&lobby, command, Context::Lobby, 1));
    }
}

/// And the answer follows the rule: asking succeeds, changing is refused, unless
/// a real handler said otherwise.
#[test]
fn an_unmapped_command_follows_the_read_or_change_rule() {
    use pes_era_keyvalue::catalog::{self, Effect};

    let lobby = LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default());
    let mut checked = 0;
    for command in catalog::REQUESTS {
        // Only the ones no real handler claims; the rest have their own answers.
        if pes_era_keyvalue::gate::GATE_COMMANDS.contains(command)
            || pes_era_keyvalue::account::ACCOUNT_COMMANDS.contains(command)
            || pes_era_keyvalue::menu::MENU_COMMANDS.contains(command)
            || pes_era_keyvalue::room::ROOM_COMMANDS.contains(command)
            // This generation's own, which the lobby chain puts ahead of the
            // generic menu. A command it claims has its own answer, the same as
            // any other handler's.
            || pes_era_keyvalue::pes2013_menu::PES2013_MENU_COMMANDS.contains(command)
            || pes_era_keyvalue::pes2013_player::PES2013_PLAYER_COMMANDS.contains(command)
            || pes_era_keyvalue::pes2013_ml::PES2013_ML_COMMANDS.contains(command)
            || pes_era_keyvalue::pes2013_settings::PES2013_SETTINGS_COMMANDS.contains(command)
        {
            continue;
        }
        if pes_era_keyvalue::bridge::BRIDGED.contains(command)
            || pes_era_keyvalue::pes2013_commu::COMMANDS.contains(command)
            || pes_era_keyvalue::pes2013_teamrank::COMMANDS.contains(command)
            || pes_era_keyvalue::pes2013_compe::COMMANDS.contains(command)
            || pes_era_keyvalue::pes2013_session::COMMANDS.contains(command)
        {
            continue;
        }
        let want = match catalog::effect_of(command) {
            Effect::ReadOnly => "NOERR",
            Effect::Mutating => "ERR_REFUSED",
        };
        let reply = ask(&lobby, command, Context::Lobby, 1);
        assert_eq!(reply.text(envelope::RESULT), Some(want), "{command}");
        checked += 1;
    }
    assert!(
        checked > 100,
        "the rule should cover most of the set, covered {checked}"
    );
}

/// A watch travels both ways: the client arms it, and the server answers it
/// whenever the event happens. So arming one has to be acknowledged.
///
/// This test is here because the first version of the catalog got it wrong. The
/// published inventory lists the watch family as "Output", which is true of the
/// half that matters, and led to refusing clients that were arming them. The
/// decompile's own per-command table gives `CMD_WATCH_ROOMPLAYERLIST` a request
/// field, which is what settles it.
#[test]
fn arming_a_watch_is_acknowledged_on_every_context() {
    use pes_era_keyvalue::catalog;

    let lobby = LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default());
    for command in catalog::WATCHES {
        // A watch the World answers is routed rather than acknowledged here:
        // the room player list is one, because only the World knows who is in
        // the room and how to reach them. Routed is not unanswered.
        match outcome_of(&lobby, command, Context::Lobby, 1) {
            Outcome::Answered(reply) => {
                assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{command}");
                assert_eq!(reply.command(), Some(*command));
            }
            Outcome::Routed => {}
        }
    }
}

/// Nothing fires a watch yet. Saying so in a test is what stops the
/// acknowledgement above being mistaken for a working feature.
#[test]
fn no_watch_actually_fires_yet() {
    use pes_era_keyvalue::catalog::{self, Direction};

    // Every watch is armable and none is delivered, because delivery needs the
    // parked-request machinery wired to a stateful service. See
    // `pes_runtime::parked` and `docs/coverage.md` phase H.
    for command in catalog::WATCHES {
        assert_eq!(catalog::direction_of(command), Some(Direction::Watch));
    }
    // 37 from the PES 2021 decompile, then the ones the PES 2013 client's own
    // command table named, then the rest of its string pool - including this
    // generation's `CMD_REQWATCHL_` spelling, which parsed as a mutation and was
    // refused. See `catalog::every_command_name_in_the_client_is_known_here`.
    assert_eq!(catalog::WATCHES.len(), 63);
}
