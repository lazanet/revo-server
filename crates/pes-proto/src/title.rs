//! Which game is speaking, and what that implies.
//!
//! This is the file to read before adding a title. The project's aim is one
//! server for every PES generation that had online play, and the way that stays
//! affordable is to keep what varies between titles as **data** here rather than
//! as branches spread through the code.
//!
//! # Two eras, and the difference that matters
//!
//! Konami reused one **outer frame** for at least fifteen years: an 8-byte
//! big-endian header, an optional 16-byte digest, a body, and the whole packet
//! XORed with a cyclic 4-byte key. [`crate::Framing`] parameterises it and every
//! title in this file uses it.
//!
//! What changes is the **body**, and it changes once:
//!
//! - [`Era::FixedBinary`] - the packet id names the command and the body is
//!   fixed-offset binary. PES5 through WE2007, PES 2009, and MGO2.
//! - [`Era::KeyValue`] - the packet id names only a transport envelope, and the
//!   body is a Blowfish-encrypted `key=value` payload whose `msg` field names the
//!   command. PES 2010 through 2013, and on present evidence PES 2021.
//!
//! That single difference is why a title profile owns body encoding while the
//! codec owns framing, and it is the reason the era is on this type rather than
//! being inferred. A `KeyValue` title has string command names, so anything
//! keyed on a `u16` packet id is era-specific by construction. See
//! [`crate::kv`].
//!
//! # What is deliberately not here
//!
//! Ports, lobby lists, advertised addresses and version strings are deployment
//! configuration. They live in the server's config file. What is here is what a
//! title *is*: its era, its framing, and the capabilities its protocol has. A
//! deployment cannot change those by editing a file, because a client will not
//! agree.

use crate::Framing;

/// How a title's message body names and lays out a command.
///
/// The one axis on which the two generations genuinely differ. Everything else
/// in the family is either shared or a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Era {
    /// The packet id is the command; the body is fixed-offset binary.
    ///
    /// PES5 through WE2007, and PES 2009. A handler is a match arm on a
    /// `u16`, and every record is a byte layout.
    FixedBinary,
    /// The packet id is an envelope; an encrypted `key=value` payload names the
    /// command in its `msg` field.
    ///
    /// PES 2010 onwards. A handler is a match arm on a string, and a record is a
    /// set of named fields, so field order stops mattering and unknown fields
    /// can be carried through instead of shifting everything after them.
    KeyValue,
}

impl Era {
    pub const fn as_str(self) -> &'static str {
        match self {
            Era::FixedBinary => "fixed-binary",
            Era::KeyValue => "key-value",
        }
    }
}

/// What one listener is for.
///
/// A role rather than a port, because the port is configuration and the role is
/// not: a client discovers every port except the first from a server list, and
/// what it expects to find at each is fixed by the game.
///
/// The vocabulary is deliberately shared across eras even though no title uses
/// every role. PES6 folds matching and chat into its lobby service; the
/// PES 2010-2013 generation splits them out. Having one vocabulary is what lets
/// the server's configuration, the gate's advertised list and the dispatch table
/// all talk about the same thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ServiceRole {
    /// First contact. Answers news, the time and the list of every other
    /// service, so its port is the one the client cannot discover and the one a
    /// DNS redirect has to catch.
    Gate,
    /// Credentials and profile management.
    Account,
    /// Lobbies, rooms and match play.
    Lobby,
    /// The network-menu surface: friends, groups, player search.
    Menu,
    /// Quick match and matchmaking, where a title separates it from the lobby.
    Matching,
    /// Text chat, where a title separates it from the lobby.
    Chat,
}

impl ServiceRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            ServiceRole::Gate => "gate",
            ServiceRole::Account => "account",
            ServiceRole::Lobby => "lobby",
            ServiceRole::Menu => "menu",
            ServiceRole::Matching => "matching",
            ServiceRole::Chat => "chat",
        }
    }

    /// Every role, for configuration validation and for tests that must cover
    /// all of them.
    pub const ALL: &'static [ServiceRole] = &[
        ServiceRole::Gate,
        ServiceRole::Account,
        ServiceRole::Lobby,
        ServiceRole::Menu,
        ServiceRole::Matching,
        ServiceRole::Chat,
    ];
}

/// A game with online play.
///
/// One value per client build that speaks a distinguishable protocol. Two
/// builds that differ only in their branding are still separate values, because
/// they are separate lobbies: players of different titles cannot play each other
/// whatever the wire says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Title {
    // --- Fixed-binary era, 2005-2007 ---
    Pes5,
    We9,
    We9Le,
    Pes6,
    We2007,

    // --- Fixed-binary era, 2007-2008 ---
    /// PES 2008, PC, 2007.
    ///
    /// The generation between PES6 and PES 2009 (its build path is
    /// `D:\soccer\we11\pes7`): PES6's framing and key, PES6's record sizes for
    /// most of what it reads, and some of PES 2009's ids and statuses. READ
    /// from a dump of the running client; see the development log.
    Pes2008,

    /// PES 2009, PC, 2008.
    ///
    /// The last fixed-binary PES, not the first key-value one: PES6's framing
    /// and key (`a6 77 95 7c`), PES6's packet ids, and fixed-offset bodies
    /// that are PES6's records grown in size. PES 2010 is where the key-value
    /// era begins, though it too shipped in 2009. See
    /// `docs/coverage.md`.
    Pes2009,

    // --- Key-value era, 2009-2012 ---
    Pes2010,
    Pes2011,
    Pes2012,
    Pes2013,

    /// PES 2014, PC, 2013 (Fox Engine).
    ///
    /// READ from a dump of the running client (`docs/pes2014-bringup.md`): the
    /// 2010-2013 frame, XOR key and Blowfish key unchanged, a gate on TCP 9010,
    /// and a command vocabulary that is PES 2013's minus the communities and
    /// plus the generated `commandautomake` codecs PES 2017 uses. Served by
    /// PES 2013's handlers until a client says otherwise.
    Pes2014,

    /// PES 2015, PC, 2014.
    ///
    /// OBSERVED on a retail client (`docs/pes2015-2016-bringup.md`): PES 2014's
    /// frame digest, XOR key and Blowfish key, a gate on TCP 15800 and a
    /// MessagePack body, which is PES 2017's body format on PES 2014's frame.
    /// Served by PES 2014's handler chain until a client says otherwise.
    Pes2015,

    /// PES 2016, PC, 2015. Same wire as [`Title::Pes2015`], OBSERVED on a
    /// retail client (`docs/pes2015-2016-bringup.md`).
    Pes2016,

    // --- Key-value era, unverified ---
    /// PES 2017, PC, 2016.
    ///
    /// Shares the 2021 generation's wire format and service layout, and is a
    /// title of its own because its HTTP replies are not the same: this one
    /// reads them as JSON where PES 2021 reads MessagePack. A server that
    /// cannot tell the two apart cannot answer both. See
    /// `docs/pes2017-terms.md`.
    Pes2017,

    /// PES 2018, PC, 2017. A retail client logs in through this server and
    /// reaches the main menu (observed 2026-10-20); the online modes are not
    /// yet run.
    ///
    /// READ from a dump of the running executable (`docs/pes2018-bringup.md`,
    /// "Read from the dump"): the gate is TCP port 10000 with PES 2017's and
    /// PES 2021's frame, and the gate body is MessagePack. Its HTTP replies are
    /// read as JSON, as PES 2017's are. Its network library is PES 2021's
    /// (`apiLevel` in `GateInfo.php`, `NclEnhancedMio`), its command vocabulary
    /// sits between the two, and it has no nation-list commands. The spec is
    /// PES 2017's with those facts recorded; a retail client logs in and reaches the
    /// main menu, so the support level is `Implemented`. See [`Title::is_2017_dialect`] for
    /// which side of the two generations its lobby and name shapes are on.
    Pes2018,

    /// PES 2019, PC, 2018 (Steam app 770240, build 1.06.00).
    ///
    /// READ from a dump of the running executable (`docs/pes2019-bringup.md`):
    /// the same gate (TCP 10000), frame, keys and message-pack body as PES
    /// 2018, a PES 2021-style player identity (`is_deleted`,
    /// `gameplayer_unique_id`, no console ids) and PES 2018's lobby
    /// vocabulary, plus an HTTP `get_stun_addr.php` lookup that PES 2018 does
    /// not have. A retail client logs in on this server, so the support level
    /// is `Implemented`.
    Pes2019,

    /// PES 2020, PC, 2019 (Steam app 996470, build 1.08.01).
    ///
    /// READ from a dump of the running executable (`docs/pes2020-bringup.md`):
    /// the same gate (TCP 10000), frame, keys and message-pack body as PES 2019
    /// and PES 2021, PES 2021's player identity and lobby vocabulary (no
    /// `CMD_GET_PLAYERLIST`, a `RELOAD` list action), and PES 2019's
    /// `get_stun_addr.php` lookup and `is_gdpr` nation record. Served by PES
    /// 2021's handlers. A retail client logs in on this server, so the support
    /// level is `Implemented`.
    Pes2020,

    /// The PES 2021 generation, served by Konami ConnectGate.
    ///
    /// Included because the plan reaches it and because leaving it out would
    /// mean discovering the type does not fit at the worst moment. Its framing
    /// is a hypothesis; see [`Framing::PES2021`].
    Pes2021,

    // --- Not a PES title ---
    /// Metal Gear Online 2, PS3, 2008.
    ///
    /// Here because it is the strongest evidence that the framing is a Konami
    /// family rather than a PES quirk: independently reverse-engineered, on
    /// another platform, two years after PES6, byte-identical header. It anchors
    /// the era model and is not otherwise served.
    Mgo2,
}

/// What one title is, as opposed to how one deployment runs it.
///
/// Everything here is a fact about a game binary. Anything a deployment may
/// choose belongs in its configuration file instead.
#[derive(Debug, Clone, Copy)]
pub struct TitleSpec {
    pub title: Title,
    pub era: Era,
    /// Short stable identifier, used in configuration and logs.
    pub id: &'static str,
    /// Human-readable name.
    pub display: &'static str,
    /// Outer-frame parameters.
    pub framing: Framing,
    /// Roles this title's client expects to find.
    ///
    /// A deployment must bind a listener for each, and the gate advertises them.
    /// A role absent here is one this title folds into another service.
    pub roles: &'static [ServiceRole],
    /// The port the client cannot discover, and so cannot be configured away.
    ///
    /// Every other port comes from the server list the gate returns, so it is a
    /// deployment's to choose; this one is not. Values come from the captured
    /// server's own configuration, which says of them: "should not be changed,
    /// because the corresponding games have those values hardcoded into them."
    ///
    /// **Two titles may share one.** PES6 and WE2007 both hardcode 10881, so a
    /// single host cannot serve both on their defaults. That is a property of
    /// the games, not a limit of this server; see the test that records it.
    ///
    /// `None` where the fixed port is not established.
    ///
    /// It is a **default**, not a constraint: a deployment's configuration may
    /// override it, which is what the PES 2013 dispute makes necessary.
    pub gate_port: Option<u16>,
    /// Players per side this title supports in one match.
    ///
    /// PES6 introduced two-a-side; PES5 is one against one.
    pub max_per_side: u8,
    /// Whether the title reports a rating alongside points.
    pub has_rating: bool,
    /// Whether picking a team tells the rest of the room.
    ///
    /// The 2006 generation answers the picker and then pushes fresh room state
    /// to everyone, so the other captain sees the pick as it happens. The 2005
    /// generation answers the picker and tells nobody; the teams surface when
    /// the match starts.
    ///
    /// Observed from both recorded sessions, in `corpus/captured-fb-match.jsonl`
    /// and `corpus/five/session-match.jsonl`. It is here rather than in a
    /// profile because it is a difference in what the server *does*, not in how
    /// a message is spelled, and the World is what decides who hears about a
    /// change.
    pub publishes_team_selection: bool,
    /// Whether the lobby is kept told where each of its players is.
    ///
    /// The fixed-binary era sends every lobby occupant a player record: the
    /// arriving player gets its own after the join is answered (`0x4220`), and
    /// the whole lobby, the mover included, gets a fresh one whenever a player
    /// enters or leaves a room (`0x4222`, carrying the room id). The key-value
    /// era keeps its lists by other means. Observed in both captured
    /// fixed-binary sessions (`corpus/captured-fb-match.jsonl`,
    /// `corpus/five/session-match.jsonl`), and inferred for PES6
    /// (docs/pes5-pes6-reference-facts.md, section 7).
    pub lobby_player_records: bool,
    /// Whether a participation toggle (`0x4363`) sends the room's address
    /// records again, to the toggler and the rest of the room. PES6's server
    /// does (inferred, the World's long-standing behaviour). The PES 2009
    /// replay answers `0x4363` with `0x4365` and `0x4364` alone (observed), and
    /// a retail PES 2009 client that was sent the records again marked the
    /// other player unreachable (OBSERVED, 2026-10-07).
    pub peer_records_on_participation: bool,
    /// Whether a player joining a room is sent its own address record among
    /// the room's. The captured PES6 join sends only the others' (one
    /// `0x4347` in a two-player room); the PES 2009 replay sends the joiner's
    /// as well (observed in both).
    pub joiner_in_own_run: bool,
    /// Whether a started match walks its room through the pre-match screens
    /// on every participant's ready.
    ///
    /// The 2006 generation: after the match is started the room is at side
    /// selection, and each time every participant has said ready the room
    /// moves to the next screen (match settings, team selection, kit
    /// selection, formation, the match itself) and the room is told the new
    /// phase on `0x4344`. Inferred from two
    /// servers that agree, docs/pes5-pes6-reference-facts.md, section 7.
    pub steps_match_setup: bool,
    /// Whether a room cannot be created with a name its lobby already has.
    ///
    /// The one PES5 source refuses it; of the PES6 sources one refuses and two
    /// do not check, so PES6 keeps accepting it. Inferred, docs/pes5-pes6-reference-facts.md, sections 5.6 and 7.
    pub unique_room_names: bool,
    /// How far this title has actually been taken.
    pub support: Support,
}

/// How much of a title is real, so a caller can tell a finished profile from a
/// declared one.
///
/// Without it the table would look complete when it is not. A title with no
/// profile still belongs here; naming the gap is the point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Support {
    /// A profile exists, its layouts are checked byte-for-byte against a
    /// capture or a retail client's accepted traffic, and retail clients have
    /// been through every mode the title has (`docs/coverage.md`, the derived
    /// compatibility table: every applicable column tested).
    ///
    /// A title can be Verified and still carry a caveat naming what was not
    /// tried (a single mode, a platform); the level is about the layouts, the
    /// caveat about the rest.
    Verified,
    /// A profile exists and a retail client accepts part of it, but at least
    /// one applicable column of the compatibility table is not yet tested on
    /// retail clients.
    Implemented,
    /// The framing is known and nothing else is written yet.
    FramingOnly,
    /// The framing itself is a hypothesis.
    Hypothesised,
}

impl Support {
    /// Whether anything outside this project has confirmed the title's layouts.
    pub const fn is_confirmed(self) -> bool {
        matches!(self, Support::Verified)
    }

    /// What an operator should expect, in one line.
    ///
    /// Reported at start-up for every title a deployment serves. Until this
    /// existed the field was declared and read by nothing, so a deployment could
    /// serve a title whose framing is a guess and find out only from a client
    /// that would not connect.
    pub const fn caveat(self) -> Option<&'static str> {
        match self {
            Support::Verified => None,
            Support::Implemented => Some(
                "a retail client gets part of the way; what it needs past that is not built \
                 or not confirmed",
            ),
            Support::FramingOnly => Some(
                "the framing is known and the layouts are inferred; no retail client has been \
                 run against this title here",
            ),
            Support::Hypothesised => Some(
                "the framing itself is unconfirmed; if it is wrong every frame fails its \
                 digest and the server will log which framing the client actually used",
            ),
        }
    }
}

impl Title {
    /// Whether this title speaks PES 2017's dialect for lobbies, rooms,
    /// matching and player names, as opposed to PES 2021's.
    ///
    /// PES 2018 is on this side. INFERRED from its command schema
    /// (`corpus/pes2018/reference/command-schema.txt`) against both siblings:
    /// the player identity of its pairing, game result and division replies is
    /// PES 2017's (`pname` beside `name`, no `is_deleted`, no
    /// `gameplayer_unique_id`), and its image has the `ADD`, `DEL` and
    /// `UPDATE` list actions, `RESULTWAIT` and `AppointOwner` but no `RELOAD`
    /// action, which is PES 2017's list merge (`docs/pes2018-bringup.md`).
    /// What PES 2018 adds on top (clans, co-op, follows) is PES 2021's
    /// vocabulary, so a handler written for it is not gated on this.
    pub const fn is_2017_dialect(self) -> bool {
        matches!(
            self,
            Title::Pes2014
                | Title::Pes2015
                | Title::Pes2016
                | Title::Pes2017
                | Title::Pes2018
                | Title::Pes2019
        )
    }

    /// The title whose handler chain answers this one.
    ///
    /// CHOSEN: PES 2015 and PES 2016 run PES 2017's handlers. READ: their
    /// images hold 238 and 274 command names, all but seven of PES 2015's
    /// (and all but a few more of PES 2016's) also in PES 2017's, with the Steam
    /// login, myClub and store commands and none of PES 2014's Master League
    /// or Konami ID ones (`corpus/pes2015/reference/command-names.txt`).
    /// Every other title is its own chain. The wire (framing, body format,
    /// gate port) stays the title's own.
    pub const fn chain_title(self) -> Title {
        match self {
            Title::Pes2015 | Title::Pes2016 => Title::Pes2017,
            other => other,
        }
    }

    /// The specification for this title.
    pub const fn spec(self) -> TitleSpec {
        match self {
            // The 2005 generation. One against one, no rating, and seven packet
            // ids that mean something else in PES6, which is why it needs its
            // own dispatch table rather than a flag.
            Title::Pes5 => TitleSpec {
                title: Title::Pes5,
                era: Era::FixedBinary,
                id: "pes5",
                display: "PES 5",
                framing: Framing::PES6,
                roles: PES_2006_ROLES,
                gate_port: Some(16001),
                max_per_side: 1,
                has_rating: false,
                publishes_team_selection: false,
                lobby_player_records: true,
                joiner_in_own_run: false,
                peer_records_on_participation: true,
                steps_match_setup: false,
                unique_room_names: true,
                // OBSERVED, docs/coverage.md: rooms, Quick Match, rankings, friends and mail all tested on two retail clients (README status tick); divisions, blocks, search also seen.
                support: Support::Verified,
            },
            Title::We9 => TitleSpec {
                id: "we9",
                display: "Winning Eleven 9",
                title: Title::We9,
                gate_port: Some(18001),
                support: Support::FramingOnly,
                ..Title::Pes5.spec()
            },
            Title::We9Le => TitleSpec {
                id: "we9le",
                display: "Winning Eleven 9 Liveware Evolution",
                title: Title::We9Le,
                gate_port: Some(19501),
                support: Support::FramingOnly,
                ..Title::Pes5.spec()
            },

            // The 2006 generation. Two-a-side, a rating, and the title this
            // project serves in full.
            Title::Pes6 => TitleSpec {
                title: Title::Pes6,
                era: Era::FixedBinary,
                id: "pes6",
                display: "PES 6",
                framing: Framing::PES6,
                roles: PES_2006_ROLES,
                gate_port: Some(10881),
                max_per_side: 2,
                has_rating: true,
                publishes_team_selection: true,
                lobby_player_records: true,
                joiner_in_own_run: false,
                peer_records_on_participation: false,
                steps_match_setup: true,
                unique_room_names: false,
                support: Support::Verified,
            },
            Title::We2007 => TitleSpec {
                id: "we2007",
                display: "Winning Eleven 2007",
                title: Title::We2007,
                // No client has run it; it must not inherit PES6's level.
                support: Support::FramingOnly,
                ..Title::Pes6.spec()
            },

            // The 2007 title, between PES6 and PES 2009. READ from a dump of
            // the running client's image: PES6's XOR key at 0xe51e24, used by
            // the frame reader
            // at 0x82c980; the gate host and port 11881 pushed together at
            // 0xb1939d; and a reply vocabulary that is PES 2009's less its
            // newest ids, with PES6's record sizes for most of them
            // (`corpus/pes2008/reference/message-table.txt`).
            Title::Pes2008 => TitleSpec {
                title: Title::Pes2008,
                id: "pes2008",
                display: "PES 2008",
                gate_port: Some(11881),
                // READ: its points table (`0x4384`, 0xb07560) has two
                // entries, and the online menu says the mode is one on one
                // (OBSERVED).
                max_per_side: 1,
                // A retail client logged in and created a room (2026-10-08).
                // OBSERVED, docs/coverage.md: rooms, Quick Match and rankings tested on two retail clients; friends and mail are not in the game (README status tick).
                support: Support::Verified,
                ..Title::Pes2009.spec()
            },

            // The 2008 title. PES6's frame, key and packet ids, with larger
            // records; everything below is from the replayed server bodies a
            // recorded session carries (docs/coverage.md).
            Title::Pes2009 => TitleSpec {
                title: Title::Pes2009,
                era: Era::FixedBinary,
                id: "pes2009",
                display: "PES 2009",
                // The XOR key is established: the tool can read nothing
                // without it. The digest is PES6's: a retail client's frames
                // pass PES6's check and it accepts this server's (OBSERVED,
                // 2026-10-07).
                framing: Framing::PES6,
                // Inferred from the server-list codes: 2 (login), 3 (main) and
                // 8 (network menu) mean what they mean in PES6. Code 1 has no
                // PES6 counterpart and is taken to be the gate.
                roles: PES_2006_ROLES,
                // Observed: a retail client dials 20010 first (2026-10-07),
                // then the login service on 20020 and the main service on
                // 20085, as the server list's codes 2 and 8 say.
                gate_port: Some(20010),
                // Inferred: eight room slots, as in PES6's two-a-side.
                max_per_side: 2,
                // Observed: a rating (500, 486) in the player record.
                has_rating: true,
                // Unknown: the tool answers no team selection. PES6's
                // behaviour, since the rest of the vocabulary is PES6's.
                publishes_team_selection: true,
                // PES6's behaviour, carried over like the rest of its vocabulary.
                lobby_player_records: true,
                joiner_in_own_run: true,
                peer_records_on_participation: false,
                steps_match_setup: true,
                unique_room_names: false,
                // Two retail clients played a match to its stored result
                // (2026-10-07); friends, mail and rankings were not exercised.
                // OBSERVED, docs/coverage.md: rooms, Quick Match, rankings, friends and mail tested on two retail clients (README status tick).
                support: Support::Verified,
            },

            // The 2010-2013 generation. One outer frame, an encrypted key-value
            // body, and six services where PES6 has four.
            //
            // PES 2010 is READ from its own executable (not packed; sections
            // at their file offsets): PES 2013's XOR key at 0x15712cc and
            // Blowfish key at 0x165c1b8, PES6's key nowhere, the `CMD_*` and
            // `MSG_*` vocabulary, and a seed server list built at 0x72cb30,
            // `server_list=[{svrtype="GATE",svraddr="pes10pcgate-e...",
            // svrport=28010,...}]`. It also carries PES 2009's network library,
            // whose getters name pes09pcgate on 20010 (0x94cc10), and does not
            // dial it: a retail client went to 28010 and was served by this
            // era's gate (OBSERVED, 2026-10-08). The 2011 and 2012 values
            // below are placeholders and nothing more.
            Title::Pes2010 => TitleSpec {
                title: Title::Pes2010,
                era: Era::KeyValue,
                id: "pes2010",
                display: "PES 2010",
                framing: Framing::PES2013,
                roles: PES_2010_ROLES,
                gate_port: Some(28010),
                max_per_side: 2,
                has_rating: true,
                publishes_team_selection: true,
                lobby_player_records: false,
                joiner_in_own_run: true,
                peer_records_on_participation: true,
                steps_match_setup: false,
                unique_room_names: false,
                // Two retail clients log in, meet in a lobby room and play a
                // match to its stored result (OBSERVED, 2026-10-08).
                // OBSERVED, docs/coverage.md: rooms, Quick Match, every ranking board, friends and mail tested on two retail clients (README status tick).
                support: Support::Verified,
            },
            Title::Pes2011 => TitleSpec {
                id: "pes2011",
                display: "PES 2011",
                title: Title::Pes2011,
                gate_port: Some(4010),
                // OBSERVED, docs/coverage.md: rooms, Quick Match, ranking boards, friends and mail tested on two retail clients (README status tick).
                support: Support::Verified,
                ..Title::Pes2010.spec()
            },
            Title::Pes2012 => TitleSpec {
                id: "pes2012",
                display: "PES 2012",
                title: Title::Pes2012,
                // OBSERVED: a retail client's connect to the gate host (the hook's
                // log, 2026-10-08), and the value the client's gate-address
                // builder passes for its three regional hosts (READ, 0x543380).
                gate_port: Some(19010),
                // OBSERVED, docs/coverage.md: rooms, Quick Match, rankings, friends and mail tested on two retail clients (README status tick).
                support: Support::Verified,
                ..Title::Pes2010.spec()
            },
            // The one title of this generation with a verified frame: a real
            // captured packet decodes and re-encodes byte for byte.
            //
            // 15010, from `corpus/pes2013/pes2013.pcap`. The client resolves
            // `pes13-pc-gate.winning-eleven.net` and connects there.
            //
            // The capture's operator redirected four hostnames with a hosts file
            // and patched nothing else. A hosts file cannot change a port, so
            // every port in that capture is one the client chose.
            //
            // 28017 has also been configured for this title, as a placeholder
            // chosen to avoid port collisions, not from the client. See
            // `corpus/pes2013/README.md`.
            Title::Pes2013 => TitleSpec {
                id: "pes2013",
                display: "PES 2013",
                title: Title::Pes2013,
                gate_port: Some(15010),
                // Two retail clients log in, meet in a lobby, and play a full
                // match through to the result the server reports, on this
                // server's replies alone (observed, 2026-09-26). The other three
                // years share the framing and have not had a client on them.
                support: Support::Verified,
                ..Title::Pes2010.spec()
            },

            // READ from the dump: the gate port is the 0x2332 (9010) in each
            // of the client's region records, beside the info URL and the gate
            // and STUN host names; frame and keys are PES 2013's. The handlers
            // and the rest of the spec are PES 2013's, inferred, until a client
            // has been served.
            Title::Pes2014 => TitleSpec {
                id: "pes2014",
                display: "PES 2014",
                title: Title::Pes2014,
                gate_port: Some(9010),
                // OBSERVED, docs/coverage.md: a room match, a Ranking Match and the rating board played on two retail clients; Friends is N/A (no screen offers Add Friend), the rating placement screen is PARTIAL (README status tick).
                support: Support::Verified,
                ..Title::Pes2013.spec()
            },

            // OBSERVED: a retail client resolves `pes15pcstun.winning-eleven.net`
            // then `pes15-pc-gate.winning-eleven.net` and connects to TCP 15800
            // (its own default). Its first gate frame passes PES 2014's digest
            // and decrypts with PES 2014's cipher, so frame and keys are the
            // same; the body is MessagePack (`BodyFormat::of`). Roles and the
            // rest are PES 2014's, CHOSEN as the closest vocabulary.
            Title::Pes2015 => TitleSpec {
                id: "pes2015",
                display: "PES 2015",
                title: Title::Pes2015,
                gate_port: Some(15800),
                // OBSERVED, docs/coverage.md: a room match, Quick Match, Online Divisions and the ranking board played on two retail clients; friends and mail are not in the game (README status tick).
                support: Support::Verified,
                ..Title::Pes2014.spec()
            },

            // OBSERVED: as PES 2015, with `pes16pcstun` and `pes16-pc-gate`.
            Title::Pes2016 => TitleSpec {
                id: "pes2016",
                display: "PES 2016",
                title: Title::Pes2016,
                gate_port: Some(15800),
                // OBSERVED, docs/coverage.md: as PES 2015: room matches, Quick Match, Online Divisions and the ranking board on two retail clients (README status tick).
                support: Support::Verified,
                ..Title::Pes2014.spec()
            },

            Title::Pes2017 => TitleSpec {
                title: Title::Pes2017,
                era: Era::KeyValue,
                id: "pes2017",
                display: "Pro Evolution Soccer 2017",
                framing: Framing::PES2021,
                roles: PES_2010_ROLES,
                // Observed: a retail client dials this and accepts the server
                // list naming GATE, ACCOUNT and MENU on it. See
                // `corpus/pes2017/reference/gate-session.txt`.
                gate_port: Some(10000),
                max_per_side: 2,
                has_rating: true,
                publishes_team_selection: true,
                lobby_player_records: false,
                joiner_in_own_run: true,
                peer_records_on_participation: true,
                steps_match_setup: false,
                unique_room_names: false,
                // A retail client completes the gate session, fetches and
                // accepts its terms, and has its Steam authentication answered
                // in a reply it reads back as NOERR. None of that is checked
                // byte for byte against a Konami server, which no longer runs,
                // so it is short of Verified.
                // OBSERVED, docs/coverage.md: rooms, Quick Match, rankings and myClub boards played on two retail clients; friends and mail are not in the game (README status tick).
                support: Support::Verified,
            },

            // Framing, port and body format READ from the dump; the rest is
            // PES 2017's, copied until a client runs.
            Title::Pes2018 => TitleSpec {
                title: Title::Pes2018,
                id: "pes2018",
                display: "Pro Evolution Soccer 2018",
                // READ: the gate port is a default constant in the client's
                // gate address getter (`FUN_140f42e70` at 0x140f42e70 returns
                // 10000) unless a QA override file exists beside the
                // executable. Same value as PES 2017 and PES 2021.
                gate_port: Some(10000),
                // OBSERVED: a retail client logs in and reaches the online
                // menu, so the framing is confirmed; `caveat()` says how far
                // play goes.
                // OBSERVED, docs/coverage.md: rooms, Quick Match, Online Divisions and
                // rankings played on two retail clients; the Friends and mail
                // column is the follow list, run through unfollow. Every
                // applicable column is tested; `caveat()` names what is untried.
                support: Support::Verified,
                ..Title::Pes2017.spec()
            },

            // READ from the dump: the same gate port constant (10000, the
            // getter at 0x1494f2d50), XOR key and Blowfish key as PES 2018.
            Title::Pes2019 => TitleSpec {
                title: Title::Pes2019,
                id: "pes2019",
                display: "Pro Evolution Soccer 2019",
                gate_port: Some(10000),
                // OBSERVED: a retail client logs in and reaches the online
                // menu, so the framing is confirmed; `caveat()` says how far
                // play goes.
                // OBSERVED, docs/coverage.md: rooms, Quick Match, Online Divisions and
                // rankings played on two retail clients; a co-op match played to
                // full time and the follow offered, taken and listed on both.
                // Lock, unlock and unfollow are not run (`caveat()`).
                support: Support::Verified,
                ..Title::Pes2017.spec()
            },

            // READ from the dump: gate port constant, XOR key and Blowfish key
            // equal PES 2021's. Everything else is PES 2021's.
            Title::Pes2020 => TitleSpec {
                title: Title::Pes2020,
                id: "pes2020",
                display: "Pro Evolution Soccer 2020",
                gate_port: Some(10000),
                // OBSERVED: a retail client logs in and reaches the online
                // menu, so the framing is confirmed; `caveat()` says how far
                // play goes.
                // OBSERVED, docs/coverage.md: Quick Match, Online Divisions and a
                // Friendly Lobby room match played to full time, the Overall
                // Ranked board and follows seen. Intermittent client aborts in
                // room matches stay open (`caveat()`).
                support: Support::Verified,
                ..Title::Pes2021.spec()
            },

            Title::Pes2021 => TitleSpec {
                title: Title::Pes2021,
                era: Era::KeyValue,
                id: "pes2021",
                display: "eFootball PES 2021",
                framing: Framing::PES2021,
                roles: PES_2010_ROLES,
                // Observed: a real client dials this, and the server list it
                // accepts advertises GATE, ACCOUNT and MENU on it. See
                // `corpus/pes2021/raw/gate-session-2026-09-14.jsonl`.
                gate_port: Some(10000),
                max_per_side: 2,
                has_rating: true,
                publishes_team_selection: true,
                lobby_player_records: false,
                joiner_in_own_run: true,
                peer_records_on_participation: true,
                steps_match_setup: false,
                unique_room_names: false,
                // A retail client authenticates, creates an account, passes the
                // live update check and reaches "Searching for an opponent" on
                // this server's replies (observed, 2026-09-15). Nothing pairs
                // two players yet, which is what keeps it short of `Verified`.
                // OBSERVED, docs/coverage.md: rooms, Quick Match, rankings and the follow list tested on two retail clients (README status tick).
                support: Support::Verified,
            },

            Title::Mgo2 => TitleSpec {
                title: Title::Mgo2,
                era: Era::FixedBinary,
                id: "mgo2",
                display: "Metal Gear Online 2",
                framing: Framing::MGO2,
                roles: &[],
                gate_port: None,
                max_per_side: 0,
                has_rating: false,
                publishes_team_selection: true,
                lobby_player_records: false,
                joiner_in_own_run: true,
                peer_records_on_participation: true,
                steps_match_setup: false,
                unique_room_names: false,
                support: Support::FramingOnly,
            },
        }
    }

    pub const fn era(self) -> Era {
        self.spec().era
    }

    /// The titles that dial the same gate port with the same frame and keys,
    /// so that one listener on that port serves all of them and tells them
    /// apart per connection (`pes_service_gate::gate_detect`).
    ///
    /// OBSERVED: PES 2015 and PES 2016 both dial 15800 (PES 2014's frame,
    /// MessagePack body). READ: PES 2017 to PES 2021 all carry the gate port
    /// constant 10000 and one XOR key and Blowfish key. `None` for a title
    /// whose gate port nobody else shares, and for PES6 and WE2007, whose
    /// shared 10881 is the fixed-binary gate and is not detected per
    /// connection.
    pub fn shared_gate_group(self) -> Option<&'static [Title]> {
        const FIFTEEN_SIXTEEN: &[Title] = &[Title::Pes2015, Title::Pes2016];
        const STEAM_GENERATION: &[Title] = &[
            Title::Pes2017,
            Title::Pes2018,
            Title::Pes2019,
            Title::Pes2020,
            Title::Pes2021,
        ];
        [FIFTEEN_SIXTEEN, STEAM_GENERATION]
            .into_iter()
            .find(|group| group.contains(&self))
    }

    /// What an operator should expect of this title, in one line.
    ///
    /// The support level's own caveat, except where a title's gap is specific
    /// enough to name. Reported at start-up for every title a deployment
    /// serves.
    pub const fn caveat(self) -> Option<&'static str> {
        match self {
            Title::Pes2009 => Some(
                "two retail clients have played room and quick matches to stored results and \
                 used chat, friends, mail, search, rankings (Division Rankings with players \
                 after a Quick Match) and invitations; the client needs \
                 its disk-timer wait patched by the hook (docs/titles.md)",
            ),
            Title::Pes5 => Some(
                "two retail clients (Original Season v8 patch) played a ranked \
                 room match and Quick Match to stored results and used friends, mail and \
                 rankings; layouts are not all checked against captured traffic, and nothing \
                 was tested on native Windows or over the internet",
            ),
            Title::Pes2008 => Some(
                "two retail clients played room and Quick Match matches to stored \
                 results and opened the rankings; not tested on native Windows or over the \
                 internet",
            ),
            Title::Pes6 => Some(
                "two retail clients played room and Quick Match matches to stored \
                 results and used chat, friends, mail, rankings, divisions and Competition \
                 entry and qualifying matches; Competition goal, assist and booking reports are \
                 partly read, 2 vs 2 rooms, room passwords and groups are untried; not tested \
                 on native Windows or over the internet",
            ),
            Title::Pes2010 => Some(
                "two retail clients played rooms and Quick Match (1 vs 1 and Ranking 2 vs 2 \
                 with a guest per console) to stored results, saw the Quick Match data panel count \
                 the people searching, and used chat, friends, mail and rankings; the PC build has no online \
                 communities, competitions or friendly-division lobby; every ranking board and \
                 the room kick were opened on a client; not tested on native \
                 Windows or over the internet",
            ),
            Title::Pes2011 => Some(
                "two retail clients played rooms and Quick Match (Ranking 1 vs 1, \
                 2 vs 2, Friendly) to stored results, communities with a Community Match, a \
                 competition qualifier and Master League Online, opened every ranking board \
                 and used friends and mail; chat and the black list are untried; \
                 not tested on native Windows or over the internet",
            ),
            Title::Pes2012 => Some(
                "two retail clients played Quick Match to a stored result, lobby \
                 and community room matches, a community league match, a competition to its champion \
                 and Master League Online, opened every ranking and used friends, mail and the \
                 black list, and Quick Match 2 vs 2 with a guest per console; chat is untried; \
                 not tested on native Windows or over the internet",
            ),
            Title::Pes2013 => Some(
                "two retail clients played rooms, Quick Match (1 vs 1 and 2 vs 2 \
                 with a guest per console), communities, cups and Master League Online to \
                 stored results and made, accepted, declined and removed friends (the client has \
                 no mail or user search); chat is untried, and so are matches with more than \
                 two consoles; not tested on native Windows or over the internet",
            ),
            Title::Pes2014 => Some(
                "two retail clients played a room match and a Ranking Match (also with a guest \
                 on each client) to the result and listed the rated players; the client has no friend list or mail (no screen \
                 offers Add Friend), the rating placement screen is partly filled, and the \
                 menu's online flags are set by the dnshook memory write; a Team Play room \
                 was played to full time through the game relay and stored, but two other Team Play matches ended in SYNC_FAILED once pad input was held; an online cup was entered and its qualifying match \
                 played to full time and credited to the cup (result screen and standings); Master League Online: two clubs \
                 were created, paired in a Quick Match, played to full time and booked (record and \
                 ranking), with no signing or selling run; replies are PES \
                 2013's, which PES 2014's command vocabulary only partly matches; not tested \
                 on native Windows or over the internet",
            ),
            Title::Pes2015 => Some(
                "two retail clients played room matches, Quick Match and Online Divisions to \
                 the result and showed the ranking board with both players (the client has no \
                 friends or mail); replies are PES 2017's handler chain, which this title's \
                 command vocabulary matches except for seven commands; a Team Play room was \
                 played to full time through the game relay; an online competition was entered by two clients and a qualifying match was played to full time with its result and rankings shown; a guest Quick Match was played to full time by two clients; \
                 myClub cards and the agent market are built from the operator's install (`[myclub] pes2015_game_dir`): a club was created and a manager hired for GP on a client, while the Top Agent list stayed empty and VS COM froze before a result; not tested on native Windows or \
                 over the internet",
            ),
            Title::Pes2016 => Some(
                "two retail clients played room matches, Team Play through the game relay, \
                 Quick Match and Online Divisions to the result and showed the ranking board \
                 with both players (the client has no friends or mail); replies are PES \
                 2017's handler chain, which this title's command vocabulary matches; an online competition was entered by two clients and a qualifying match was played to full time with its result and rankings shown; a guest Quick Match was played to full time by two clients; \
                 events are untried, and myClub cards and the agent market (`[myclub] pes2016_game_dir`) are built and untried on a client; not tested \
                 on native Windows or over the internet",
            ),
            Title::Pes2017 => Some(
                "two retail clients played Quick Match, the Friendly Match Lobby, \
                 Team Play and Online Divisions to stored results, and myClub vs COM was played; \
                 chat, friends and Quick Match cancel are untried; an online competition was entered by two clients, a qualifying match was played to full time and its result and rankings showed, the playoff is untried; not tested on native Windows \
                 or over the internet",
            ),
            Title::Pes2018 => Some(
                "two retail clients played a Friendly Match Lobby room match, Quick Match \
                 and Online Divisions to full time, the ranking boards showed both players, \
                 myClub vs COM was played to a result, and a co-op match against the COM was \
                 played and followed, locked, unlocked and unfollowed, and an online competition was entered by two clients and two qualifying matches were played to full time with their results and rankings shown, and a clan was created, joined, accepted and left and its ranking shown, and an operator event was entered and played to full time; the playoff, a clan match and the myClub \
                 market are untried",
            ),
            Title::Pes2019 => Some(
                "two retail clients played Quick Match, Online Divisions and a Friendly \
                 Match Lobby room match to stored results, the ranking boards showed data, and \
                 a co-op match against the COM was played to full time and the follow taken; \
                 myClub vs COM and a myClub Ranked Match between two clients were played to a stored result; two clients entered an online competition and played a qualifying match to its result and rankings; a clan was created, joined, accepted, \
                 left and ranked; an operator event was entered and played to its awards screen; Team Play, a clan match and the rest of the myClub market are untried (an agent \
                 signing was made, its draw rates showed 100% white, and a manager was hired for GP and listed)",
            ),
            Title::Pes2020 => Some(
                "two retail clients played Quick Match, a rematch, Online Divisions and a \
                 Friendly Match Lobby room match to full time, the ranking board showed data, \
                 follows were run end to end, a myClub club was created, a clan was created, joined \
                 and ranked, an operator event was entered and played to full time, a myClub \
                 Ranked Match and a co-op 3 vs COM match were played to full time and stored; room \
                 matches sometimes end in a client abort, and Team Play and a clan match are untried (an agent's \
                 Signing Conditions summed to 100% and a manager was hired for GP and left the market list)",
            ),
            Title::Pes2021 => Some(
                "two retail clients played Quick Match, Online Divisions, the \
                 Friendly Match Lobby, Team Play lobbies, clans and myClub ranked matches; \
                 co-op between two clients, Online Tournaments and more than two real clients \
                 in Team Play are untried; not tested on native Windows or over the internet",
            ),
            _ => self.spec().support.caveat(),
        }
    }

    pub const fn as_str(self) -> &'static str {
        self.spec().id
    }

    /// Resolve a configuration identifier.
    #[allow(clippy::should_implement_trait)] // returns Option, not Result: an unknown id has no error to report
    pub fn from_str(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|t| t.as_str() == id)
    }

    /// Whether two titles can share a lobby.
    ///
    /// Never, at present, and the honest answer is that it is a property of the
    /// pair rather than of the era: two titles with identical wire formats are
    /// still different binaries with different netcode, and a match between them
    /// would desynchronise even if the lobby let them meet. Kept as a method so
    /// the question has one answer instead of being re-decided at each call
    /// site.
    pub fn can_share_lobby_with(self, other: Self) -> bool {
        self == other
    }

    /// Every title this server knows about, including the ones it cannot serve.
    pub const ALL: &'static [Title] = &[
        Title::Pes5,
        Title::We9,
        Title::We9Le,
        Title::Pes6,
        Title::We2007,
        Title::Pes2008,
        Title::Pes2009,
        Title::Pes2010,
        Title::Pes2011,
        Title::Pes2012,
        Title::Pes2013,
        Title::Pes2014,
        Title::Pes2015,
        Title::Pes2016,
        Title::Pes2017,
        Title::Pes2018,
        Title::Pes2019,
        Title::Pes2020,
        Title::Pes2021,
        Title::Mgo2,
    ];
}

/// Services the 2005-2007 generation expects.
///
/// Four listeners: a gate that answers news and the server list, a login
/// service, the network menu, and the main service that owns lobbies, rooms and
/// matches. Matching and chat are folded into the lobby service.
const PES_2006_ROLES: &[ServiceRole] = &[
    ServiceRole::Gate,
    ServiceRole::Account,
    ServiceRole::Menu,
    ServiceRole::Lobby,
];

/// Services the 2010-2013 generation expects.
///
/// Six, splitting out matching and chat that the earlier generation folds in.
/// The role names come from the `svrtype` tokens the gate advertises, so they are
/// on the wire.
const PES_2010_ROLES: &[ServiceRole] = &[
    ServiceRole::Gate,
    ServiceRole::Matching,
    ServiceRole::Lobby,
    ServiceRole::Menu,
    ServiceRole::Account,
    ServiceRole::Chat,
];

impl core::fmt::Display for Title {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_identifier_is_unique_and_round_trips() {
        // Identifiers are what a configuration file names, so a duplicate would
        // silently serve the wrong title.
        let mut seen: Vec<&str> = Title::ALL.iter().map(|t| t.as_str()).collect();
        seen.sort();
        let before = seen.len();
        seen.dedup();
        assert_eq!(seen.len(), before, "duplicate title identifier");

        for title in Title::ALL {
            assert_eq!(Title::from_str(title.as_str()), Some(*title));
        }
        assert_eq!(Title::from_str("pes2099"), None);
    }

    #[test]
    fn the_two_eras_are_split_where_the_body_encoding_changes() {
        // Not by year. MGO2 and PES 2009 are from 2008 and are fixed-binary;
        // PES 2010 shipped in 2009 and is key-value.
        for title in [
            Title::Pes5,
            Title::We9,
            Title::We9Le,
            Title::Pes6,
            Title::We2007,
            Title::Pes2008,
            Title::Pes2009,
            Title::Mgo2,
        ] {
            assert_eq!(title.era(), Era::FixedBinary, "{title}");
        }
        for title in [
            Title::Pes2010,
            Title::Pes2011,
            Title::Pes2012,
            Title::Pes2013,
            Title::Pes2021,
        ] {
            assert_eq!(title.era(), Era::KeyValue, "{title}");
        }
    }

    #[test]
    fn every_title_shares_the_family_frame() {
        // The reason one codec serves all of them. A title whose prefix is not
        // 24 bytes would need its own decoder, and this is where that would show
        // up rather than at the first packet.
        for title in Title::ALL {
            assert_eq!(title.spec().framing.prefix_len(), 24, "{title}");
        }
    }

    #[test]
    fn a_generation_shares_its_service_roles() {
        // The client decides how many listeners there are, so titles of one
        // generation cannot differ here. A per-title list would let them.
        assert_eq!(Title::Pes6.spec().roles, Title::We2007.spec().roles);
        assert_eq!(Title::Pes2010.spec().roles, Title::Pes2013.spec().roles);
        assert_ne!(
            Title::Pes6.spec().roles.len(),
            Title::Pes2013.spec().roles.len()
        );
    }

    #[test]
    fn every_served_title_has_a_gate_and_a_lobby() {
        // The two roles nothing works without: the gate is the port the client
        // cannot discover, and the lobby is where a match comes from.
        for title in Title::ALL {
            let spec = title.spec();
            if spec.roles.is_empty() {
                continue;
            }
            assert!(spec.roles.contains(&ServiceRole::Gate), "{title}");
            assert!(spec.roles.contains(&ServiceRole::Lobby), "{title}");
            assert!(
                spec.gate_port.is_some() || spec.support == Support::Hypothesised,
                "{title}"
            );
        }
    }

    #[test]
    fn the_gate_port_collisions_are_the_games_doing() {
        // PES6 and WE2007 both hardcode 10881, so one host cannot serve both on
        // their defaults. The recorded session's configuration has the WE2007
        // line commented out for exactly this reason.
        //
        // PES 2015 and PES 2016 share 15800, and PES 2017 to PES 2021 share
        // 10000. Each group has one frame, one XOR key and one Blowfish key, so
        // the cipher cannot tell them apart, but they are served on that one
        // port all the same: a listener identifies the title per connection
        // from the first request, then from the HTTP requests the same address
        // made, then from a configured default
        // (`pes_service_gate::gate_detect`). A collision outside a group is a
        // mistake and `shared_gate_group` is how this test knows.
        //
        // Recorded rather than asserted away, because a future title colliding
        // with an existing one should show up here rather than as two
        // listeners fighting over a port.
        let mut collisions: Vec<(Title, Title)> = Vec::new();
        for (i, a) in Title::ALL.iter().enumerate() {
            for b in &Title::ALL[i + 1..] {
                match (a.spec().gate_port, b.spec().gate_port) {
                    (Some(x), Some(y)) if x == y => collisions.push((*a, *b)),
                    _ => {}
                }
            }
        }
        type Pair = (Title, Title);
        let (served_on_one_port, still_a_collision): (Vec<&Pair>, Vec<&Pair>) = collisions
            .iter()
            .partition(|(a, b)| a.shared_gate_group().is_some_and(|group| group.contains(b)));
        assert_eq!(
            still_a_collision,
            vec![&(Title::Pes6, Title::We2007)],
            "{collisions:?}",
        );
        assert_eq!(
            served_on_one_port,
            vec![
                &(Title::Pes2015, Title::Pes2016),
                &(Title::Pes2017, Title::Pes2018),
                &(Title::Pes2017, Title::Pes2019),
                &(Title::Pes2017, Title::Pes2020),
                &(Title::Pes2017, Title::Pes2021),
                &(Title::Pes2018, Title::Pes2019),
                &(Title::Pes2018, Title::Pes2020),
                &(Title::Pes2018, Title::Pes2021),
                &(Title::Pes2019, Title::Pes2020),
                &(Title::Pes2019, Title::Pes2021),
                &(Title::Pes2020, Title::Pes2021),
            ],
            "{collisions:?}",
        );
    }

    #[test]
    fn a_gate_group_is_titles_with_one_gate_port() {
        for title in Title::ALL {
            let Some(group) = title.shared_gate_group() else {
                continue;
            };
            assert!(group.contains(title));
            for other in group {
                assert_eq!(other.spec().gate_port, title.spec().gate_port, "{other}");
            }
        }
    }

    #[test]
    fn the_key_value_generation_has_a_port_per_title() {
        // Four distinct gates, so all four can run side by side, which is the
        // whole point of one process serving every title.
        //
        // Only PES 2013's is evidence. The other three are placeholders; see
        // the spec.
        let ports: Vec<Option<u16>> = [
            Title::Pes2010,
            Title::Pes2011,
            Title::Pes2012,
            Title::Pes2013,
        ]
        .iter()
        .map(|t| t.spec().gate_port)
        .collect();
        assert_eq!(
            ports,
            vec![Some(28010), Some(4010), Some(19010), Some(15010)]
        );
    }

    #[test]
    fn pes2014_has_the_gate_port_and_frame_read_from_its_image() {
        // READ from the dump: port 0x2332 in each region record (0x200f664),
        // XOR key 5b 9f 2e 64 at 0x202daf8, and the Blowfish key as immediates
        // in the frame reader. The frame is PES 2013's; the body is JSON, which
        // is the envelope's business, not the spec's.
        let spec = Title::Pes2014.spec();
        assert_eq!(spec.gate_port, Some(9010));
        assert_eq!(spec.framing.key, Title::Pes2013.spec().framing.key);
        assert_eq!(spec.id, "pes2014");
        assert_eq!(Title::from_str("pes2014"), Some(Title::Pes2014));
        assert_eq!(spec.support, Support::Verified);
        assert!(Title::Pes2014.caveat().is_some());
        assert!(Title::ALL.contains(&Title::Pes2014));
    }

    #[test]
    fn pes2015_and_pes2016_have_the_gate_port_and_frame_observed_from_clients() {
        // OBSERVED: TCP 15800, and a first frame that passes PES 2014's digest
        // and decrypts with its cipher.
        for (title, id) in [(Title::Pes2015, "pes2015"), (Title::Pes2016, "pes2016")] {
            let spec = title.spec();
            assert_eq!(spec.gate_port, Some(15800));
            assert_eq!(spec.framing.key, Title::Pes2014.spec().framing.key);
            assert_eq!(spec.id, id);
            assert_eq!(Title::from_str(id), Some(title));
            assert_eq!(spec.support, Support::Verified);
            assert!(title.caveat().is_some());
            assert!(title.is_2017_dialect());
            assert!(Title::ALL.contains(&title));
        }
    }

    #[test]
    fn pes2018_has_the_frame_and_gate_port_read_from_its_image() {
        // READ from the dump: XOR key 5b 9f 2e 64 at 0x142de3b8c, gate port
        // 10000 at 0x140f42e70. Both equal PES 2017's and PES 2021's, so the
        // spec is the shared one; this pins the facts so a later edit that
        // diverges has to say why.
        let spec = Title::Pes2018.spec();
        assert_eq!(spec.gate_port, Some(10000));
        assert_eq!(spec.framing, Title::Pes2017.spec().framing);
        assert_eq!(spec.framing, Title::Pes2021.spec().framing);
        assert_eq!(spec.era, Era::KeyValue);
        assert_eq!(spec.support, Support::Verified);
    }

    #[test]
    fn pes2019_has_the_frame_and_gate_port_read_from_its_image() {
        // READ from the dump: XOR key 5b 9f 2e 64 at 0x142f7f394, the
        // Blowfish key at 0x142f59ff0 (identical to PES 2018's), gate port
        // 10000 returned by the getter at 0x1494f2d50.
        let spec = Title::Pes2019.spec();
        assert_eq!(spec.gate_port, Some(10000));
        assert_eq!(spec.framing, Title::Pes2018.spec().framing);
        assert_eq!(spec.era, Era::KeyValue);
        assert_eq!(spec.support, Support::Verified);
        assert!(Title::Pes2019.is_2017_dialect());
        assert_eq!(Title::from_str("pes2019"), Some(Title::Pes2019));
    }

    #[test]
    fn pes2020_has_the_frame_and_gate_port_read_from_its_image() {
        // READ from the dump: XOR key 5b 9f 2e 64 at 0x1434a4bcc and the
        // 56-byte Blowfish key at 0x143464fa0 (each occurs once, both equal
        // to PES 2021's), gate host `pes20-x64-gate.cs.konami.net`.
        let spec = Title::Pes2020.spec();
        assert_eq!(spec.gate_port, Some(10000));
        assert_eq!(spec.framing, Title::Pes2021.spec().framing);
        assert_eq!(spec.era, Era::KeyValue);
        assert_eq!(spec.support, Support::Verified);
        assert!(!Title::Pes2020.is_2017_dialect());
        assert_eq!(Title::from_str("pes2020"), Some(Title::Pes2020));
        assert!(Title::Pes2020.caveat().is_some());
    }

    #[test]
    fn capability_differences_within_a_generation_are_real() {
        // PES6 introduced two-a-side and a rating; PES5 has neither. These used
        // to be predicates spread across the code, which meant every new title
        // was an edit to each of them.
        assert_eq!(Title::Pes5.spec().max_per_side, 1);
        assert!(!Title::Pes5.spec().has_rating);
        assert_eq!(Title::Pes6.spec().max_per_side, 2);
        assert!(Title::Pes6.spec().has_rating);
    }

    #[test]
    fn support_is_declared_rather_than_implied() {
        // A table that looks complete and is not is worse than a short one.
        assert_eq!(Title::Pes6.spec().support, Support::Verified);
        assert_eq!(Title::Pes2013.spec().support, Support::Verified);
        // Every applicable column of docs/coverage.md's derived table tested
        // on retail clients.
        for t in [
            Title::Pes5,
            Title::Pes2008,
            Title::Pes2009,
            Title::Pes2010,
            Title::Pes2011,
            Title::Pes2012,
            Title::Pes2014,
            Title::Pes2015,
            Title::Pes2016,
            Title::Pes2017,
            Title::Pes2021,
            Title::Pes2018,
            Title::Pes2019,
            Title::Pes2020,
        ] {
            assert_eq!(t.spec().support, Support::Verified, "{t}");
        }
        assert_eq!(Title::We2007.spec().support, Support::FramingOnly);
        // WE9 and WE9 LE share PES5's profile but no client has run them.
        assert_eq!(Title::We9.spec().support, Support::FramingOnly);
        assert_eq!(Title::We9Le.spec().support, Support::FramingOnly);
    }

    #[test]
    fn pes2009_is_pes6_framed_with_pes6_roles() {
        let spec = Title::Pes2009.spec();
        assert_eq!(spec.era, Era::FixedBinary);
        assert_eq!(spec.framing, Framing::PES6);
        assert_eq!(spec.roles, Title::Pes6.spec().roles);
        assert_eq!(spec.gate_port, Some(20010));
        assert_eq!(Title::from_str("pes2009"), Some(Title::Pes2009));
        assert!(Title::Pes2009
            .caveat()
            .is_some_and(|c| c.contains("disk-timer")));
        // Every other title keeps its support level's own words.
        assert!(Title::Pes6
            .caveat()
            .is_some_and(|c| c.contains("Competition")));
        assert_eq!(Title::Pes2013.spec().support, Support::Verified);
        assert!(Title::Pes2021
            .caveat()
            .is_some_and(|c| c.contains("Online Divisions")));
        assert!(Title::Pes2010
            .caveat()
            .is_some_and(|c| c.contains("every ranking board")));
        assert!(Title::Pes2012
            .caveat()
            .is_some_and(|c| c.contains("Quick Match")));
        assert_eq!(Title::We9.caveat(), Support::FramingOnly.caveat());
    }

    #[test]
    fn pes2008_is_pes6_framed_on_its_own_gate_port() {
        let spec = Title::Pes2008.spec();
        assert_eq!(spec.era, Era::FixedBinary);
        assert_eq!(spec.framing, Framing::PES6);
        assert_eq!(spec.roles, Title::Pes6.spec().roles);
        assert_eq!(spec.gate_port, Some(11881));
        assert_eq!(spec.max_per_side, 1);
        assert_eq!(Title::from_str("pes2008"), Some(Title::Pes2008));
    }

    #[test]
    fn no_two_titles_share_a_lobby() {
        for a in Title::ALL {
            for b in Title::ALL {
                assert_eq!(a.can_share_lobby_with(*b), a == b, "{a} and {b}");
            }
        }
    }
}
