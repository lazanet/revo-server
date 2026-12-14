//! Every command a PES 2017 or PES 2021 client's binary defines, sent through
//! the real profile, gets an answer that is not a refusal.
//!
//! A refusal always ends the client's flow in an error dialog, and every
//! refusal found so far on a live client (`C_HHFD_0096`, `C_DXJE_0096`,
//! `C_MWLL_0096`) was a command nothing had implemented yet. This fails if one
//! comes back, whichever handler causes it. A command the profile routes to the
//! World is answered from the World's reply, not here, and is skipped.

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_era_keyvalue::schema;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, Title};

/// Refused on purpose, each for a stated reason. Anything else refused fails.
///
/// The catalog refuses a mutating command it cannot carry out, because
/// acknowledging a change that did not happen is a lie the client acts on (see
/// `crate::catalog`). These are the ones it still refuses for this generation:
///
/// - The server list, which the gate refuses unless the deployment configures
///   one, since a wrong address sends the client somewhere silent.
/// - PES 2017's console sign-ins (a PSN ticket, an Xbox session), which a PC
///   client does not send, and its competition league, which nothing runs.
const REFUSED_ON_PURPOSE: &[&str] = &[
    "CMD_GET_SVRLIST",
    "CMD_AUTH_NPTICKET",
    "CMD_SET_XSESSION",
    "CMD_JOIN_COMPLG",
    "CMD_REQWATCH_COMPLG_PLAYERNUM",
];

#[test]
fn no_command_the_binary_defines_is_refused() {
    for title in [Title::Pes2021, Title::Pes2017] {
        let p = profile(title, &Pes2021Config::default());
        let mut refused = Vec::new();
        for (name, command) in schema::for_title(title).unwrap() {
            if command.is_http() {
                continue;
            }
            let mut request = KvMessage::new();
            request
                .set_text(envelope::MSG, name)
                .set_num(envelope::RQID, 7)
                .set_text("svrtype", "MENU")
                .set_text("client", "NETCLIENT")
                .set_num("pid", 141458799);
            // Routed to the World, which answers it; see `tests/pes2021_rooms.rs`.
            if p.handler()
                .world_command(pes_world::ConnId(0), &request)
                .is_some()
            {
                continue;
            }
            let reply = p.answer(&request);
            if reply.text(envelope::RESULT) == Some("ERR_REFUSED")
                && !REFUSED_ON_PURPOSE.contains(&name.as_str())
            {
                refused.push(name.clone());
            }
        }
        assert!(
            refused.is_empty(),
            "{title:?} refuses {} commands: {refused:?}",
            refused.len()
        );
    }
}
