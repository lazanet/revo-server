//! The gate: news, the time, and where every other service is.
//!
//! This is `ServiceRole::Gate` for the fixed-binary era. The role exists in both
//! eras and means the same thing in each: the port the client cannot discover,
//! answering the list from which it discovers everything else. The PES 2010
//! generation has its own gate on its own port with its own commands, and when
//! that is written it is a second profile of this role rather than a second
//! concept.
//!
//! Named `pes-service-gate` rather than `pes-service-news` because news is one of
//! the four things it answers and the least important of them.
//!
//! Every title in this family contacts this service before anything else. The
//! client asks it where the login and lobby servers are, and until it answers
//! nothing else in the server is reachable. That is why this is the first thing
//! built after the protocol layer: without it a retail client never gets as far
//! as a login screen, so no amount of lobby work is testable against anything but
//! a harness.
//!
//! Four requests, none of which touch domain state:
//!
//! | Request | Reply | What it carries |
//! |---|---|---|
//! | `0x2005` | `0x2002`, `0x2003`, `0x2004` | Where the other services are |
//! | `0x2006` | `0x2007` | Server clock, as a Unix timestamp |
//! | `0x2008` | `0x2009`, `0x200a`, `0x200b` | Message of the day |
//! | `0x2200` | `0x2201`, `0x2203` | Ranking URLs, empty in practice |
//!
//! # Why this is its own crate
//!
//! `docs/coverage.md` suggested folding it into `pes-title-pes6`. That turns
//! out to be wrong: all four requests mean the same on PES5 and PES6, so the
//! service is shared by PES5, WE9, PES6
//! and WE2007. Putting it in the PES6 crate would make a future `pes-title-pes5`
//! depend on PES6 for no reason.
//!
//! # Why it implements `TitleProfile`
//!
//! Every handler answers from configuration, so all four go through
//! [`pes_runtime::TitleProfile::handle_directly`] and the `World` this service's
//! runtime owns stays empty. What it gets in return is the shared codec, outbox,
//! write coalescing and the unhandled-packet seam. The coalescing is not
//! incidental: a server-list request is three packets and a news request is three
//! or more, and they should leave as one write each.

//! # Which generation this serves
//!
//! Split deliberately, because the role outlives the encoding.
//!
//! | Layer | Module | Applies to |
//! |---|---|---|
//! | What is served | [`config`] | Every generation |
//! | Clock | [`clock`] | Every generation |
//! | Binary encoding on port 10881 | [`binary`] | PES5, WE9, PES6, WE2007 |
//! | HTTP gate request | [`gate`] | PES 2013, and probably the 2020 generation |
//! | HTTP server around it | [`http`] | PES 2013, and probably the 2020 generation |
//! | Where news comes from | [`provider`] | Every generation |
//!
//! The captured PES 2013 session in `corpus/pes2013/` shows both of this
//! service's jobs already moved to HTTP by then: `POST /ntl/api/GateInfo.php`
//! for the server list and `GET .../info_en.txt` for the message of the day.
//! The PES 2019 and 2020 executables carry those same two hostnames under the
//! newer domain (READ, their GateInfo URL lists), so the 2020 generation is very likely still on
//! that shape.
//!
//! So [`binary::NewsProfile`] does **not** carry forward past PES6, and
//! [`config::NewsConfig`] does.

pub mod account_services;
pub mod assets;
pub mod binary;
pub mod caller;
pub mod clock;
pub mod config;
pub mod esys;
pub mod gate;
pub mod gate_detect;
pub mod http;
pub mod limit;
pub mod livedata;
#[cfg(feature = "listener")]
pub mod net;
pub mod pes2009_web;
pub mod provider;
pub mod rankings;
pub mod service_detect;

pub use binary::NewsProfile;
pub use clock::{Clock, FixedClock, SystemClock};
pub use config::{NewsConfig, NewsItem, ServerEntry, ServerRole};
pub use gate::GateInfoRequest;
pub use http::{HttpGate, HttpRequest, HttpResponse, InfoFiles, InfoPath};
pub use provider::{ChainNews, FileNews, NewsFeed, NewsProvider, Refresher, StaticNews};
