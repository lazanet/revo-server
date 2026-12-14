//! One listener serving every context the 2021 generation uses.
//!
//! The older titles give each context its own port and the client reconnects to
//! the one it wants. The 2021 generation does not: a recorded session advertises
//! `GATE`, `ACCOUNT` and `MENU` with the same `svrport`, and the client
//! reconnects to that single port tagging each request with the context it
//! means (observed, in `corpus/pes2021/raw/gate-session-2026-09-14.jsonl`).
//!
//! So this composes the three handlers behind one service. The composition
//! itself is [`crate::service::Chain`], which already tries each half in turn;
//! what this adds is the configuration a 2021 deployment needs and a context
//! check that accepts all three rather than warning about two of them.

use std::sync::Arc;

use pes_proto::Title;

use crate::account::{AccountHandler, AccountStore};
use crate::catalog::CatalogHandler;
use crate::context::Context;
use crate::eula::NationList;
use crate::gate::GateHandler;
use crate::gateinfo::GateInfo;
use crate::menu::MenuHandler;
use crate::pes2021_events::Alongside;
use crate::pes2021_menu::Pes2021MenuHandler;
use crate::service::{Chain, ContextService};
use crate::svrlist::ServerListReply;

/// Gate, account and menu on one listener, with the catalog and then the
/// client's own command schema behind them, and the World link in front.
///
/// The order is the order a client uses them in, which is also the order that
/// answers the most requests soonest: every session starts at the gate. The
/// World link answers nothing, so it costs nothing in front; it is first so its
/// side effects and renders are the ones taken. See [`crate::pes2021_world`].
///
/// Competitions and the player's own myClub state sit beside the whole chain
/// rather than in it: a result the World link records also moves a standing,
/// and [`crate::pes2021_events::Alongside`] hands the World both.
pub type Pes2021Profile = ContextService<Alongside<Pes2021Own, Pes2021Chain>>;

/// Events, eFootball League, Matchday and the player's own myClub state. See
/// [`crate::pes2021_events`] and [`crate::pes2021_myclub`].
pub type Pes2021Own = Chain<
    crate::pes2018_features::Pes2018Features,
    Chain<
        crate::pes2021_events::Pes2021Competitions,
        Chain<crate::pes2021_myclub::Pes2021MyClub, crate::pes2014_ml::Pes2014Ml>,
    >,
>;

/// Everything else, first claim wins.
pub type Pes2021Chain = Chain<
    crate::pes2021_world::Pes2021World,
    Chain<
        Chain<
            crate::pes2021_coop::Pes2021Coop,
            Chain<
                crate::pes2021_clan::Pes2021Clans,
                Chain<
                    crate::pes2021_social::Pes2021Social,
                    crate::pes2021_division::Pes2021Divisions,
                >,
            >,
        >,
        Chain<
            Chain<crate::pes2021_rooms::Pes2021Rooms, crate::pes2021_news::Pes2021News>,
            Chain<
                GateHandler,
                Chain<
                    AccountHandler,
                    Chain<
                        Pes2021MenuHandler,
                        Chain<
                            Chain<
                                crate::pes2013_compe::Pes2013Compe,
                                Chain<
                                    crate::pes2021_settings::Pes2021Settings,
                                    crate::competition::CompetitionEntry,
                                >,
                            >,
                            Chain<MenuHandler, Chain<CatalogHandler, crate::schema::SchemaHandler>>,
                        >,
                    >,
                >,
            >,
        >,
    >,
>;

/// What a deployment configures for this generation.
///
/// Grouped so the composition below does not take six positional arguments, and
/// so a caller that only wants to change one thing does not have to know the
/// rest.
#[derive(Debug, Clone, Default)]
pub struct Pes2021Config {
    /// What the gate advertises. `None` refuses the list, which is the safe
    /// default: a wrong address sends a client somewhere silent.
    pub server_list: Option<ServerListReply>,
    /// Versions, news and the URL list. See [`crate::gateinfo`].
    pub info: GateInfo,
    /// Which nations the EULA picker offers. See [`crate::eula`].
    pub nations: NationList,
    /// Players created while the server runs. See [`crate::account::AccountStore`].
    ///
    /// Held here because a profile is built per connection and this must not
    /// be: a client creates its player on one connection and asks for it on
    /// the next.
    pub accounts: AccountStore,

    /// Everyone searching for a quick match. Shared for the same reason
    /// accounts are: the two players being paired arrive on different
    /// connections, and a queue built per connection would never see both.
    pub queue: crate::matchmaking::MatchQueue,
    /// Pair each search with a made-up opponent. A test aid; see
    /// [`crate::pes2021_menu::Pes2021MenuHandler::phantom_opponent`].
    pub phantom_opponent: bool,
    /// What players set about themselves and read back, shared across
    /// connections for the same reason. See [`crate::player_settings`].
    pub settings: crate::player_settings::PlayerSettings,
    /// Who entered which competition, shared across connections because a
    /// player enters on one and asks how many others have on the next. See
    /// [`crate::competition`].
    pub competitions: crate::competition::CompetitionEntries,

    /// Where `CMD_LOGIN`'s SteamID is checked against the account table.
    /// `None` preserves the pre-identity behaviour: every login succeeds. See
    /// [`crate::account::AccountHandler::with_login_gate`].
    pub login: Option<pes_identity::LoginGate>,
    /// The Konami ID posts PES 2014's login identity is tied to. See
    /// [`crate::account::AccountHandler::with_konami_logins`].
    pub konami: Option<crate::konami_login::KonamiLogins>,
    /// `CMD_GET_DMM_ONLINE_NEWS`'s one record. See
    /// [`crate::pes2021_menu::OnlineNewsFeed`].
    pub online_news: crate::pes2021_menu::OnlineNewsFeed,
    /// The events, eFootball League competitions and Matchdays this
    /// deployment runs. Empty runs none. See [`crate::competitions`].
    pub schedule: crate::competitions::SharedSchedule,
    /// `CMD_CHECK_CHEAT`'s allowlist. Off (accepts everything) unless a
    /// deployment configures one. See [`crate::cheat`].
    pub cheat: crate::cheat::CheatPolicy,
    /// The myClub economy and its catalogue, built once at start-up from
    /// `[myclub]` and the operator's game database. `None` hosts no economy.
    /// See [`crate::pes2021_myclub_book`].
    pub myclub: Option<crate::pes2021_myclub_book::SharedEconomy>,
    /// This title's myClub cards, from `[myclub] pes2017_game_dir` and its
    /// siblings, built for the title this listener serves. `None`
    /// serves none. See [`crate::pes2017_myclub`].
    pub myclub_cards: Option<Arc<crate::pes2017_myclub::CardSource>>,
    /// The game relay PES 2017's Team Play rooms run on. Off answers every
    /// `CMD_GET_GAMERELAY` peer to peer. See
    /// [`crate::pes2021_menu::TeamPlayRelay`].
    pub team_play_relay: crate::pes2021_menu::TeamPlayRelay,
    /// The game relay PES 2020's quick matches run on. Off answers every
    /// `CMD_GET_GAMERELAY` peer to peer. See
    /// [`crate::pes2021_menu::MatchRelay`].
    pub match_relay: crate::pes2021_menu::MatchRelay,
    /// The TURN server PES 2020 is given over the gate. Off answers
    /// `CMD_GET_TURN_SERVER_LIST` with no servers. See
    /// [`crate::pes2021_menu::TurnOffer`].
    pub turn_offer: crate::pes2021_menu::TurnOffer,
}

/// Build the profile one listener serves.
pub fn profile(wire_title: Title, config: &Pes2021Config) -> Pes2021Profile {
    // The service speaks the title's own wire; the handlers are the chain
    // title's (CHOSEN, see `Title::chain_title`).
    let title = wire_title.chain_title();
    // Per connection, like the profile: the account handler decides the login
    // and the World link reports only what it decided.
    let identity = crate::account::ConnectionIdentity::for_title(wire_title)
        .with_titles(config.settings.clone());
    // The gate session of PES 2015 and PES 2016 is PES 2014's shape
    // (OBSERVED, `docs/pes2015-2016-bringup.md`); the commands after it are
    // PES 2017's.
    let gate_title = match wire_title {
        Title::Pes2015 | Title::Pes2016 => Title::Pes2014,
        other => other,
    };
    let mut gate = GateHandler::for_title(gate_title)
        .with_nations(config.nations.clone())
        .with_info(config.info.clone());
    if let Some(list) = &config.server_list {
        gate = gate.with_server_list(list.clone());
    }
    let competitions = crate::pes2021_events::Pes2021Competitions::new(
        title,
        config.schedule.clone(),
        config.settings.clone(),
    )
    .with_identity(identity.clone(), config.accounts.clone());
    let search_gate = competitions.clone();
    // PES 2018's typed replies come first: the events and myClub handlers
    // behind it would otherwise claim these commands with the bare
    // acknowledgement. See `crate::pes2018_features`.
    let own = Chain::new(
        crate::pes2018_features::Pes2018Features::new(title, config.settings.clone())
            .with_identity(identity.clone()),
        Chain::new(
            competitions.clone(),
            Chain::new(
                crate::pes2021_myclub::Pes2021MyClub::new(title, config.settings.clone())
                    .with_identity(identity.clone())
                    .with_economy(config.myclub.clone())
                    .with_cards(config.myclub_cards.clone())
                    .with_competitions(competitions),
                // Master League Online, PES 2014 only. See `crate::pes2014_ml`.
                crate::pes2014_ml::Pes2014Ml::new(title, config.settings.clone())
                    .with_identity(identity.clone()),
            ),
        ),
    );
    ContextService::bind(
        wire_title,
        Alongside::new(
            own,
            Chain::new(
                // Both titles send `CMD_GET_GAMERESULTS`; see
                // `crate::pes2021_world::Pes2021World::with_match_records`.
                {
                    let world =
                        crate::pes2021_world::Pes2021World::new(title, config.accounts.clone())
                            .for_wire(wire_title)
                            .with_identity(identity.clone())
                            .with_match_records()
                            .with_queue(config.queue.clone())
                            .with_search_gate(search_gate);
                    // PES 2017's myClub keeps its results elsewhere
                    // (`crate::pes2017_myclub`).
                    let world = if title == Title::Pes2021 && config.myclub.is_some() {
                        world.with_form(config.settings.clone())
                    } else {
                        world
                    };
                    if title == Title::Pes2014 {
                        world.with_ml_teams(config.settings.clone())
                    } else {
                        world
                    }
                },
                // Directly behind the World link, clans and then players among
                // themselves: every command they claim goes to the World, ahead of
                // anything that could answer it from the schema or, for
                // `CMD_GET_PLAYERINFO` and `CMD_SET_PLAYERPROFILE`, from the account
                // context's configuration. See `crate::pes2021_clan` and
                // `crate::pes2021_social`.
                Chain::new(
                    // Co-op, ahead of the catalog and the schema, which would
                    // otherwise only acknowledge its commands. See
                    // `crate::pes2021_coop`.
                    Chain::new(
                        crate::pes2021_coop::Pes2021Coop::for_title(title),
                        Chain::new(
                            crate::pes2021_clan::Pes2021Clans::for_title(title),
                            Chain::new(
                                crate::pes2021_social::Pes2021Social::for_title(title)
                                    .with_settings(config.settings.clone()),
                                // Online Divisions, answered from the World's
                                // standings. See `crate::pes2021_division`.
                                crate::pes2021_division::Pes2021Divisions::for_title(title),
                            ),
                        ),
                    ),
                    Chain::new(
                        // Lobbies, rooms and chat, which reach the World and are answered
                        // from it. Ahead of everything that answers from configuration.
                        Chain::new(
                            crate::pes2021_rooms::Pes2021Rooms::for_title(title)
                                .for_wire(wire_title),
                            // Ahead of the gate, which answers the older titles'
                            // announcement list empty. See `crate::pes2021_news`.
                            crate::pes2021_news::Pes2021News::new(
                                title,
                                config.info.information.clone(),
                            ),
                        ),
                        Chain::new(
                            gate,
                            Chain::new(
                                {
                                    let account = AccountHandler::for_title(title)
                                        .with_store(config.accounts.clone())
                                        .with_identity(identity.clone());
                                    let account = match &config.konami {
                                        Some(k) => account.with_konami_logins(k.clone()),
                                        None => account,
                                    };
                                    match &config.login {
                                        Some(gate) => account.with_login_gate(gate.clone()),
                                        None => account,
                                    }
                                },
                                // Ahead of the generic menu handler, which is the older
                                // generations'. These commands are this one's and their shapes
                                // come from a capture of it.
                                Chain::new(
                                    Pes2021MenuHandler {
                                        queue: config.queue.clone(),
                                        server_env_as_text: matches!(
                                            title,
                                            Title::Pes2014
                                                | Title::Pes2017
                                                | Title::Pes2018
                                                | Title::Pes2019
                                        ),
                                        pes2014: title == Title::Pes2014,
                                        multi_rooms_only: matches!(
                                            wire_title,
                                            Title::Pes2014 | Title::Pes2015 | Title::Pes2016
                                        ),
                                        phantom_opponent: config.phantom_opponent,
                                        online_news: config.online_news.clone(),
                                        identity: Some(identity.clone()),
                                        cheat: config.cheat.clone(),
                                        team_play_relay: if matches!(
                                            title,
                                            Title::Pes2014
                                                | Title::Pes2017
                                                | Title::Pes2018
                                                | Title::Pes2019
                                        ) {
                                            config.team_play_relay.clone()
                                        } else {
                                            Default::default()
                                        },
                                        // PES 2019 plays a 1v1 peer to peer and that
                                        // connects (OBSERVED), but its co-op session
                                        // between two clients does not
                                        // (OBSERVED 2026-10-22: `ER_CONNECT`
                                        // `failed_reason` 2 on both, as PES 2020's quick
                                        // match did), so only co-op players get the relay. PES 2018's co-op
                                        // answered the same way (OBSERVED 2026-10-23).
                                        match_relay: match title {
                                            Title::Pes2020 => config.match_relay.clone(),
                                            Title::Pes2019 | Title::Pes2018 => config
                                                .match_relay
                                                .clone()
                                                .only_when(crate::pes2021_coop::in_coop),
                                            _ => Default::default(),
                                        },
                                        turn_offer: match title {
                                            Title::Pes2020 => config.turn_offer.clone(),
                                            _ => Default::default(),
                                        },
                                    },
                                    Chain::new(
                                        // A player's own records, ahead of the
                                        // catalog, which refuses a save it cannot
                                        // keep.
                                        // Competition entry beside them: the catalog
                                        // refuses `CMD_JOIN_COMPLG` as a mutation it
                                        // cannot keep. See `crate::competition`.
                                        Chain::new(
                                            crate::pes2013_compe::Pes2013Compe::enabled_for(title),
                                            Chain::new(
                                                crate::pes2021_settings::Pes2021Settings::new(
                                                    title,
                                                    config.settings.clone(),
                                                )
                                                .with_identity(identity.clone())
                                                .with_card_gen(
                                                    config.myclub_cards.as_ref().map(|c| c.gen()),
                                                ),
                                                crate::competition::CompetitionEntry::new(
                                                    title,
                                                    config.competitions.clone(),
                                                )
                                                .with_identity(identity.clone()),
                                            ),
                                        ),
                                        Chain::new(
                                            // One block. This generation joins the
                                            // World's lobby with CMD_JOIN_LOBBY and a
                                            // block inside it with CMD_JOIN_BLOCK,
                                            // which is answered whatever it names; but
                                            // an empty block list sends a PES 2017
                                            // client to "block not found" and never
                                            // to the room list (inferred, read from
                                            // the client: decoder 0x400b31a, handler
                                            // 0x3536f38's `nodata`). Chosen: its name
                                            // and size.
                                            MenuHandler::default()
                                                .with_blocks(vec![crate::menu::Block::new(
                                                    "Block 1", 100,
                                                )])
                                                .with_own_player(
                                                    crate::bridge::OwnPlayer::Admitted(
                                                        identity.clone(),
                                                    ),
                                                ),
                                            // Last: whatever the client's binary defines that nothing
                                            // above implements is acknowledged, not refused. See
                                            // `crate::schema`.
                                            Chain::new(
                                                CatalogHandler::for_context(Context::Gate)
                                                    .with_schema(title),
                                                crate::schema::SchemaHandler::for_title(title),
                                            ),
                                        ),
                                    ),
                                ),
                            ),
                        ),
                    ),
                ),
            ),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::ContextHandler;
    use pes_proto::KvMessage;

    /// A client creates its player on one connection and asks for it on the
    /// next, so two profiles built from one config have to agree.
    #[test]
    fn a_player_created_on_one_connection_is_there_on_the_next() {
        use crate::account::{PLAYER_HAS_DATA, PLAYER_NAME};

        let config = Pes2021Config::default();
        let ask = |command: &str, name: Option<&str>| {
            let mut m = KvMessage::new();
            m.set_num(crate::envelope::RQID, 1)
                .set_text(crate::envelope::MSG, command)
                .set_text(crate::envelope::SVRTYPE, Context::Account.svrtype());
            if let Some(name) = name {
                m.set_text(PLAYER_NAME, name);
            }
            // Each connection logs in as the same Steam id before asking, as
            // a client does; the store keeps the player between them.
            let p = profile(Title::Pes2021, &config);
            let mut login = KvMessage::new();
            login
                .set_num(crate::envelope::RQID, 1)
                .set_text(crate::envelope::MSG, "CMD_LOGIN")
                .set_text(crate::envelope::SVRTYPE, Context::Account.svrtype())
                .set_text("username", &format!("{:x}", 76561198101724527_u64));
            p.handler().answer(&login).expect("answered");
            p.handler().answer(&m).expect("answered")
        };

        assert_eq!(
            ask("CMD_GET_PLAYER_DATA", None).text(PLAYER_HAS_DATA),
            Some("NO")
        );
        ask("CMD_CREATE_PLAYER", Some("someone"));
        let reply = ask("CMD_GET_PLAYER_DATA", None);
        assert_eq!(
            reply.text(PLAYER_HAS_DATA),
            Some("YES"),
            "the second connection lost the player"
        );
        assert_eq!(
            reply
                .record(crate::account::PLAYER_PROFILE_NAME)
                .and_then(|player| player.text(PLAYER_NAME)),
            Some("someone"),
        );
    }

    #[test]
    fn one_listener_declares_all_three_contexts() {
        let p = profile(Title::Pes2021, &Pes2021Config::default());
        for context in [Context::Gate, Context::Account, Context::Menu] {
            assert!(p.handler().serves(context), "{context} is not served");
        }
    }

    /// A context this generation does not put on the gate's port is still not
    /// served, so a genuinely misdirected request is still reported.
    #[test]
    fn a_context_that_is_not_multiplexed_is_still_a_mismatch() {
        let p = profile(Title::Pes2021, &Pes2021Config::default());
        assert!(!p.handler().serves(Context::Chat));
    }

    #[test]
    fn the_gates_own_commands_still_answer() {
        let p = profile(Title::Pes2021, &Pes2021Config::default());
        let mut request = KvMessage::new();
        request
            .set_text("msg", "CMD_GET_EULA_NATION_LIST")
            .set_num("rqid", 1)
            .set_text("svrtype", "GATE");
        assert_eq!(p.answer(&request).text("result"), Some("NOERR"));
    }

    /// The point of the composition: an account command answers on the same
    /// listener the gate is on.
    #[test]
    fn an_account_command_answers_on_the_gates_listener() {
        let p = profile(Title::Pes2021, &Pes2021Config::default());
        let account_command = AccountHandler::default().commands()[0];
        let mut request = KvMessage::new();
        request
            .set_text("msg", account_command)
            .set_num("rqid", 2)
            .set_text("svrtype", "ACCOUNT");
        let reply = p.answer(&request);
        assert_eq!(reply.text("msg"), Some(account_command));
        assert!(
            reply.text("result").is_some(),
            "it answered rather than dropping it"
        );
    }
}
