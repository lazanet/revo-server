//! The key-value era: PES 2010 through 2013.
//!
//! The other half of `pes_proto::Era`. The outer frame is the family's, and
//! `pes-proto` already handles it; what this crate holds is everything inside
//! that frame, which is where the two generations part company.
//!
//! # One packet id, many commands
//!
//! The fixed-binary era names a command with the packet id and answers on
//! `id + 1`. This era does neither. **Every request and every reply travels on
//! `0x0060`**, the command is a `msg` field inside a Blowfish-encrypted
//! key-value payload, and a client matches a reply to its request by the `rqid`
//! it sent.
//!
//! That single difference is why `pes_runtime::RequestKey` exists. Keyed on the
//! packet id, a coverage report for this era would have exactly one row however
//! many commands were missing, and the unhandled-command seam would send the
//! same refusal for every one of them.
//!
//! # What is known, and how well
//!
//! The frame and the payload grammar are **verified**: a real client frame from
//! `corpus/pes2013/` decodes end to end through this crate and re-encodes to the
//! same bytes.
//!
//! The session flow and the request fields come from published reverse
//! engineering of the PES 2010 client, which decompiled all 123 call sites that
//! send a command. That work is explicit about what it could not resolve, and
//! the honest summary is that **request** fields are well established and most
//! **response** fields are not: the client parses several of them through
//! functions the decompile could not follow.
//!
//! The one response convention that is established, and it is the important one,
//! is that a reply carries a `result` field holding `NOERR` or one of 116 named
//! `ERR_*` codes. That is this era's equivalent of the four-byte status the
//! other era sends, and it is what lets the seam answer a command it does not
//! implement with something the client understands.
//!
//! **No recorded session exists for this generation**, so nothing here
//! can be checked the way the PES6 layouts were.
//! Every reply this crate builds is unverified against a real client until
//! somebody runs one.

pub mod account;
pub mod avatar;
pub mod bridge;
pub mod catalog;
pub mod cheat;
pub mod client_error;
pub mod competition;
pub mod competitions;
pub mod context;
pub mod envelope;
pub mod eula;
pub mod gate;
pub mod gateinfo;
pub mod handshake;
pub mod konami_login;
pub mod lists;
pub mod live;
pub mod match_records;
pub mod matchmaking;
pub mod menu;
pub mod ml_names;
pub mod ml_player_params;
pub mod moment;
pub mod pairing;
pub mod pes2010;
pub mod pes2010_2012_community;
pub mod pes2011;
pub mod pes2011_commu;
pub mod pes2011_commu_challenge;
pub mod pes2011_commu_league;
pub mod pes2011_commu_ranks;
pub mod pes2011_commu_team;
pub mod pes2011_commu_versus;
pub mod pes2011_ratings;
pub mod pes2012_commu_topics;
pub mod pes2012_ratings;
pub mod pes2013_commu;
pub mod pes2013_commu_completion;
pub mod pes2013_commu_reads;
pub mod pes2013_commu_standings;
pub mod pes2013_commu_stats;
pub mod pes2013_compe;
pub mod pes2013_compe_views;
pub mod pes2013_division;
pub mod pes2013_lists;
pub mod pes2013_match;
pub mod pes2013_menu;
pub mod pes2013_ml;
pub mod pes2013_player;
pub mod pes2013_quickmatch;
pub mod pes2013_ratings;
pub mod pes2013_session;
pub mod pes2013_settings;
pub mod pes2013_social;
pub mod pes2013_teamrank;
pub mod pes2014_http;
pub mod pes2014_ml;
pub mod pes2014_pushes;
pub mod pes2014_ratings;
pub mod pes2017_myclub;
pub mod pes2017_myclub_market;
pub mod pes2017_myclub_tuning;
pub mod pes2018_features;
pub mod pes2018_reply;
pub mod pes2021;
pub mod pes2021_clan;
pub mod pes2021_coop;
pub mod pes2021_division;
pub mod pes2021_events;
pub mod pes2021_gp_achievements;
pub mod pes2021_menu;
pub mod pes2021_myclub;
pub mod pes2021_myclub_achievements;
pub mod pes2021_myclub_auctions;
pub mod pes2021_myclub_book;
pub mod pes2021_myclub_catalogue;
pub mod pes2021_myclub_config;
pub mod pes2021_myclub_economy;
pub mod pes2021_myclub_items;
pub mod pes2021_myclub_presents;
pub mod pes2021_myclub_scouts;
pub mod pes2021_myclub_store;
pub mod pes2021_myclub_trades;
pub mod pes2021_myclub_trainers;
pub mod pes2021_myclub_tuning;
pub mod pes2021_myclub_weekly;
pub mod pes2021_news;
pub mod pes2021_rooms;
pub mod pes2021_settings;
pub mod pes2021_social;
pub mod pes2021_world;
pub mod player_profile;
pub mod player_settings;
pub mod playerinfo;
pub mod room;
pub mod roomlist;
pub mod schema;
pub mod service;
pub mod steam_login;
pub mod svrlist;
pub mod watches;

pub use account::AccountProfile;
pub use bridge::WorldBridge;
pub use catalog::{CatalogHandler, Direction, Effect};
pub use context::Context;
pub use envelope::{BodyError, ResultCode, ENVELOPE_ID};
pub use gate::GateProfile;
pub use menu::{Block, MenuProfile, SessionLimits};
pub use room::{GameEnv, MatchPhase, PeerEndpoint, RoomProfile, RoomState, Side};
pub use service::{Chain, ContextHandler, ContextService, Fidelity, SharedRender};
pub use svrlist::{GateServer, ServerListReply};
