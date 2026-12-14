//! Identity for PES lobby servers.
//!
//! Split in two so that titles and backends vary independently:
//!
//! - **Frontends** ([`credential`]) turn a title's login payload into a
//!   [`Credential`]. Adding a title adds an extractor.
//! - **Backends** ([`provider`]) resolve a credential to an [`Account`]. Adding a
//!   forum, an OAuth provider or a database adds a backend.
//!
//! Neither knows about the other, which is what lets PES6's bearer token and
//! PES 2021's Steam ticket land in the same account table.

pub mod auth;
pub mod credential;
pub mod nonsteam;
pub mod password;
pub mod provider;
pub mod signed;
pub mod username;

pub use auth::{AuthMode, KonamiIdStep, LoginBackend, LoginGate, UserLink};
pub use credential::{
    bearer_from_hex, bearer_from_pes6_login, bearer_hex, generate_game_password,
    generate_pes2008_token, generate_pes6_key, konami_id_from_kv, md5_hex, pes2008_code_accepted,
    pes2008_key_credential, pes2009_challenge, pes2009_game_login_digest, pes2009_key_credential,
    pes6_code_accepted, pes6_login_digest, serial_from_kv, steam_ticket, verify_game_password,
    verify_game_password_md5, Credential, BEARER_TOKEN_LEN, BEARER_TOKEN_RANGE, GAME_PASSWORD_LEN,
    PES2008_CODE_ALPHABET, PES2008_TOKEN_LEN, PES6_KEY_LEN,
};
pub use provider::{
    Account, AccountStatus, CachingIdentity, ChainIdentity, IdentityError, IdentityProvider,
    MemoryIdentity, RejectAllTickets, Resolution, SteamValidating, TicketValidator,
};
