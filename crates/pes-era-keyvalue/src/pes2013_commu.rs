//! PES 2013's communities: the reads and the join, from the World's groups.
//!
//! [`crate::bridge`] already routes creating, leaving, disbanding and
//! expelling to the World. This handler sits in front of it for PES 2013 and
//! takes the commands whose replies the client's own parsers have now been
//! read for (`commu.c`): the community
//! record, the member list, the joined list and the search, plus the join,
//! which in this title needs nobody's approval, and a creation that carries a
//! description.
//!
//! # Reply shapes
//!
//! OBSERVED (static, from the dump of the running client): every key and its
//! codec type, that a community record travels as element `i` of a list even
//! when there is only one (`commu_info=[{...}]`), the tables `commu_type`,
//! `commu_division`, `lang`, `commu_card_open_level`, `contribution_prize` and
//! `is_login` are checked against (a value outside its table makes the client
//! refuse the whole record), the limit of three joined communities and twenty
//! search results per page, and the `ERR_*` names the client handles for each
//! command. Not checked against traffic: no server of this generation survives.
//!
//! CHOSEN, because nothing the World models fills them: `commu_type`
//! `OWNER_COMMU` (every group here was made by a player), no password,
//! `lang` `ANY`, `category_id` 0 (a home city's is its city id, OBSERVED),
//! `commu_card_open_level` `MEMBER_ALL`,
//! every rank and match count 0 until `crate::pes2013_commu_standings` knows
//! the community (it then fills `commu_division`, `commu_total_rank`,
//! `one_free_match_num`, `team_rank_match_num` and `win_average`, the last
//! two from Inter Community Matches, which are not kept yet),
//! `contribution_prize` `NO_LEVEL`, `npid` empty, and which `ERR_*` name each
//! refusal maps to. A member's `team_match_nice_num` is the team-rank votes
//! they have received (`crate::pes2013_teamrank`). A player belongs to one community
//! at a time (the World's group rule); a second is refused with the client's
//! own `ERR_TOOMANYCOMMU`.
//!
//! SEAMS on that rule. The client allows its home city plus two communities
//! (`JOINED_MAX`); the World keeps one group per player, so the second
//! community is refused with `ERR_TOOMANYCOMMU` and the third slot is
//! unreachable. A client read of `CMD_JOIN_COMMU`'s refusal dialog would show
//! whether a fourth deserves a different name. Nothing prunes a city joined
//! and never played in, because a player has exactly one home city, replaced
//! by the next `CMD_SET_DEFAULT_COMMU` and not added to. An owner withdrawing
//! is refused as `ERR_COMMUNITY_PLAYERISCOMMUOWNER`, the name the client lists
//! for expelling an owner; its `CMD_WITHDRAW_COMMU` list names no owner
//! refusal, so a read of that command's dialog must show what it does with it.
//! Taking an invitation to a community is the unlocated half of the client's
//! invitation path (`docs/pes2013-live-commands.md`, session section 3): a
//! read must find what writes the type-10 invitation record, and which
//! message carries the community to join.
//!
//! # The Open Community of a home city
//!
//! Every player also belongs to a default community, the Open Community of
//! the home city they chose. OBSERVED in the client's first-time scene
//! (`0x56a2d0` sends, `0x56aa40` reads): it asks `CMD_GET_JOINEDCOMMULIST`
//! and, in `0x56a390`, looks through `clist` for a record whose `commu_type`
//! is `DEFAULT_COMMU` (index 0 of enum table 11, stored at record offset
//! `0x54`). With one it goes straight on (`+0x1b5` set, state `0xd`); with
//! none it shows the home-city choice (`0x56a120`) and then sends
//! `CMD_SET_DEFAULT_COMMU` with the chosen `city_id` (a number, `0x5897a0`),
//! whose reply it reads for `result` alone. So the choice is kept per player
//! ([`DEFAULT_COMMU_KEY`], through the World as `Command::SaveProfileData`),
//! and the joined list carries that city's record first, which is what stops
//! the client asking again at the next login.
//!
//! CHOSEN: a city's community is numbered [`DEFAULT_COMMU_BASE`] plus its
//! `city_id`, far above any id the World hands a group; its name is
//! [`city_name`] (the city's English name from the client's own table, else
//! [`DEFAULT_COMMU_NAME`]); its members are the players who chose that city, none shown as
//! logged in but the asker, and it has no owner. `CMD_GET_COMMU_INFO` and
//! `CMD_GET_COMMU_MEMBERLIST` for it are answered here, not by the World.
//!
//! # A player's community card
//!
//! OBSERVED: `CMD_GET_COMMU_CARD` is sent by the card object at `0x639820`
//! with one field, `plist=[pid,...]`, built raw from a list of players. Its
//! reply is read by `0x6392f0` through the table codec, every field required:
//! `commu_info` (text, a record re-parsed by `0x638e60`), `pname` (text),
//! `pid` (int32) and `xuid` (type 6, the 64-bit reader). `0x638e60` reads the
//! record as `commu_id` (int32), `commu_name` (text), `lang` (text, enum
//! table 39), `member_num` (int32) and `commu_description` (text). The client's
//! only error name for the command is `ERR_DATANOTFOUND`.
//!
//! READ (2026-10-04): the card exists for one screen. Its object is built
//! only by the post-match screen (`0x6396f0`, called from `0x5ef7b6`), whose
//! state machine `0x5ef9b0` lists every other player of the match (`0x5844e0`
//! per slot, skipping the player's own pid, `0x54d450`), asks for their card,
//! and on `NOERR` builds the dialog "This Community has been recommended by
//! %s. Would you like to join this Community too?" (`0x5ef440` -> `0x6d6ff0`,
//! set up at `0x6d6cb0`) from `pname` and the record; Yes joins that
//! community. Nothing on that path compares the record with the player's own
//! communities. A reply whose `result` is not `NOERR` fails the task
//! (`0x589860` -> `0x589650`), and the screen runs it with its error-dialog
//! flag clear (`0x57c100(card, 3, 0x66, 1, 1, 0)`, `0x57c020`), so it moves
//! on with no dialog and no error. So the server decides what is recommended:
//! the card is the first listed player's community the asker is not in, a
//! World group before a home city (CHOSEN order), and `ERR_DATANOTFOUND` when
//! there is none. `xuid` is 0, as everywhere else on PC.
//!
//! # Versus results, and the commands this client never sends
//!
//! Every match result and every community description passes through here on
//! its way to the client, and is observed for the versus results the client
//! fetches over HTTP (`COMMU_STATS`); see `crate::pes2013_commu_stats`.
//!
//! The league, versus-match, apply/reply/cancel, `CMD_SET_COMMU_TEAM` and
//! `CMD_GET_COMMU_RANKING` commands are left refused on purpose. OBSERVED
//! (re-read 2026-10-02): each name appears once in the image, referenced only
//! by its entry in the shared command-kind table (`0x15e0b90..0x15e0d60`),
//! which nothing references entry by entry; no builder, no reply reader, no
//! error-table entry. `docs/pes2013-live-commands.md` section 1 has the table.
//!
//! The current community, seasons, results and rankings are answered by
//! `crate::pes2013_commu_reads`, through this handler.
//!
//! SEAM, left to the handlers behind this one: `CMD_GET_COMMU_INDUCEMENT`,
//! which sends no fields and whose reply `0x63df40` reads `commu_info`
//! through `0x59b450`, a record reader that builds its field paths from
//! strings it assembles at run time, so its field set was not recovered; any
//! reply ends the job, and a bare `NOERR` leaves the client's record
//! untouched. `CMD_GET_COMMU_CARDLIST`, `CMD_GET_COMMU_TEAM` and
//! `CMD_GET_COMMU_TEAMLIST` are never sent (re-read 2026-10-02; only the
//! kind table names them).

use pes_proto::KvMessage;
use pes_runtime::parked::{Correlation, Parked, UNCORRELATED};
use pes_world::command::{GroupSelect, GroupView, Message, Operation, Reject};
use pes_world::ids::{GroupId, ProfileId};
use pes_world::model::{GroupMember, GroupRecord};
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::player_settings::{self, PlayerSettings};
use crate::service::{ContextHandler, Fidelity};

/// The commands this handler routes.
pub const COMMANDS: &[&str] = &[
    "CMD_CREATE_COMMU",
    "CMD_GET_COMMU_INFO",
    "CMD_GET_COMMU_MEMBERLIST",
    "CMD_GET_JOINEDCOMMULIST",
    "CMD_JOIN_COMMU",
    "CMD_SEARCH_COMMU",
    "CMD_SET_DEFAULT_COMMU",
    "CMD_GET_COMMU_CARD",
    // `crate::pes2013_commu_reads::COMMANDS`, answered through this handler.
    "CMD_SET_CURRENT_COMMU",
    "CMD_RESET_CURRENT_COMMU",
    "CMD_GET_MYCOMMUINFO",
    "CMD_GET_COMMU_REMOVAL",
    crate::pes2013_commu_reads::WATCH_REMOVAL,
    crate::pes2013_commu_reads::MODE_COUNT,
    "CMD_GET_COMMU_TOTALRESULT",
    "CMD_GET_COMMU_CONTRIBUTIONRESULT",
    "CMD_GET_COMMU_SEASONRESULTLIST",
    "CMD_GET_COMMU_CONTRIBUTIONLIST",
    "CMD_GET_COMMU_TEAMCOMPLETEINFO",
    "CMD_GET_COMMU_OVERALLRANKING",
    "CMD_GET_COMMU_TEAMRANK_TOP100",
    "CMD_GET_COMMU_PLAYEREVALUATIONRANKING",
    "CMD_GET_COMMU_TOTALOVERALLRANKING",
    "CMD_GET_COMMU_MATCH_RANK",
    "CMD_GET_COMMU_CONTRIBUTIONRANKING",
    "CMD_GET_COMMU_SEASONINFO",
];

/// The `SaveProfileData` key a player's home city is kept under. **Chosen**;
/// see `crate::player_settings`.
pub const DEFAULT_COMMU_KEY: &str = "pes2013.defaultcommu";

/// The id of city 0's Open Community; city `n`'s is this plus `n`. CHOSEN:
/// inside the client's u32 `commu_id` and the World's i32 group id, and
/// beyond any group the World will have numbered.
pub const DEFAULT_COMMU_BASE: i64 = 2_000_000_000;

/// The most cities an id is kept for, so every city's id stays an i32.
pub const DEFAULT_COMMU_CITIES: i64 = 100_000_000;

/// A city's community name. CHOSEN; see the module note.
pub const DEFAULT_COMMU_NAME: &str = "Open Community";

/// Real names for home cities, by `city_id`.
///
/// READ from the retail install's game data, not the executable: the home-city
/// choice scene (`0x56a120`) is a GUI scene (message id `0x2c700a9`) and its
/// city table is entry 23 of `img/dt04.img`, 252 records of 1952 bytes from
/// offset 32 of the inflated entry. A record is a 12-byte header (`u8 0`,
/// `u8 11`, `u16` city id, `u16` population in thousands, `u16` country,
/// `u16` map x, `u16` map y) then 20 name slots of 97 bytes, one per language,
/// the first English. The ids are unique, 1 to 252. The 10 "Other regions" rows
/// (one per country, population 0) share a name and are left out: such a city
/// keeps [`DEFAULT_COMMU_NAME`].
///
/// OBSERVED on a retail PC client (2026-10-13): picking Brugge, listed third,
/// sent `city_id=244`, this table's id for it, and My Communities then showed
/// "Brugge (Open Community)" from the record's `commu_name` as sent. Names are
/// the English slot; the
/// record carries no language, so every client sees English.
pub const CITY_NAMES: &[(i64, &str)] = &[
    (1, "Vienna"),
    (2, "Brussels"),
    (3, "London"),
    (4, "Manchester"),
    (5, "Birmingham"),
    (6, "Liverpool"),
    (7, "Leeds"),
    (8, "Sheffield"),
    (9, "Bristol"),
    (10, "Newcastle upon Tyne"),
    (11, "Swansea"),
    (12, "Wolverhampton"),
    (13, "Stoke-on-Trent"),
    (14, "Norwich"),
    (15, "Sunderland"),
    (16, "Wigan"),
    (17, "Reading"),
    (18, "West Bromwich"),
    (19, "Southampton"),
    (21, "Paris"),
    (22, "Marseille"),
    (23, "Lyon"),
    (24, "Toulouse"),
    (25, "Nice"),
    (26, "Nantes"),
    (27, "Strasbourg"),
    (28, "Montpellier"),
    (29, "Bordeaux"),
    (30, "Rennes"),
    (31, "Lille"),
    (32, "Saint-Étienne"),
    (33, "Bastia"),
    (34, "Brest"),
    (35, "Reims"),
    (36, "Nancy"),
    (37, "Ajaccio"),
    (38, "Lorient"),
    (39, "Valenciennes"),
    (40, "Troyes"),
    (41, "Montbéliard"),
    (42, "Évian-les-Bains"),
    (44, "Berlin"),
    (45, "Hamburg"),
    (46, "Munich"),
    (47, "Cologne"),
    (48, "Frankfurt am Main"),
    (49, "Essen"),
    (50, "Dortmund"),
    (51, "Stuttgart"),
    (52, "Düsseldorf"),
    (53, "Bremen"),
    (54, "Hanover"),
    (55, "Nuremberg"),
    (56, "Gelsenkirchen"),
    (57, "Mönchengladbach"),
    (58, "Augsburg"),
    (59, "Freiburg im Breisgau"),
    (60, "Mainz"),
    (61, "Leverkusen"),
    (62, "Wolfsburg"),
    (63, "Fürth"),
    (64, "Sinsheim"),
    (66, "Dublin"),
    (67, "Rome"),
    (68, "Milan"),
    (69, "Naples"),
    (70, "Turin"),
    (71, "Palermo"),
    (72, "Genoa"),
    (73, "Bologna"),
    (74, "Florence"),
    (75, "Bari"),
    (76, "Catania"),
    (77, "Verona"),
    (78, "Parma"),
    (79, "Cagliari"),
    (80, "Bergamo"),
    (81, "Novara"),
    (82, "Udine"),
    (83, "Cesena"),
    (84, "Pescara"),
    (85, "Siena"),
    (87, "Amsterdam"),
    (88, "Rotterdam"),
    (89, "The Hague"),
    (90, "Utrecht"),
    (91, "Eindhoven"),
    (92, "Almere"),
    (93, "Groningen"),
    (94, "Breda"),
    (95, "Nijmegen"),
    (96, "Enschede"),
    (98, "Lisbon"),
    (99, "Oporto"),
    (100, "Braga"),
    (101, "Coimbra"),
    (102, "Leiria"),
    (103, "Aveiro"),
    (104, "Paços de Ferreira"),
    (106, "Edinburgh"),
    (107, "Madrid"),
    (108, "Barcelona"),
    (109, "Valencia"),
    (110, "Seville"),
    (111, "Zaragoza"),
    (112, "Malaga"),
    (113, "Murcia"),
    (114, "Palma de Mallorca"),
    (115, "Bilbao"),
    (116, "Vigo"),
    (117, "Granada"),
    (118, "Pamplona"),
    (119, "San Sebastián"),
    (120, "A Coruña"),
    (121, "Getafe"),
    (122, "Valladolid"),
    (124, "Zürich"),
    (125, "Copenhagen"),
    (126, "Helsinki"),
    (127, "Oslo"),
    (128, "Stockholm"),
    (129, "Sarajevo"),
    (130, "Sofia"),
    (131, "Zagreb"),
    (132, "Athens"),
    (133, "Budapest"),
    (134, "Bucharest"),
    (135, "Belgrade"),
    (136, "Ljubljana"),
    (137, "Istanbul"),
    (138, "Prague"),
    (139, "Warsaw"),
    (140, "Moscow"),
    (141, "St. Petersburg"),
    (142, "Bratislava"),
    (143, "Kiev"),
    (144, "Algiers"),
    (145, "Luanda"),
    (146, "Douala"),
    (147, "Abidjan"),
    (148, "Cairo"),
    (149, "Accra"),
    (150, "Casablanca"),
    (151, "Lagos"),
    (152, "Dakar"),
    (153, "Johannesburg"),
    (154, "Nairobi"),
    (155, "Toronto"),
    (156, "San Jose"),
    (157, "Tegucigalpa"),
    (158, "Mexico City"),
    (159, "Guadalajara"),
    (160, "Monterrey"),
    (161, "Panama City"),
    (162, "New York"),
    (163, "Los Angeles"),
    (164, "Chicago"),
    (165, "Houston"),
    (166, "Phoenix"),
    (167, "Philadelphia"),
    (168, "San Antonio"),
    (169, "San Diego"),
    (170, "Dallas"),
    (171, "San Francisco"),
    (172, "Boston"),
    (174, "Buenos Aires"),
    (175, "Santa Cruz"),
    (176, "São Paulo"),
    (177, "Rio de Janeiro"),
    (178, "Salvador"),
    (179, "Brasilia"),
    (180, "Fortaleza"),
    (181, "Belo Horizonte"),
    (182, "Curitiba"),
    (183, "Pôrto Alegre"),
    (184, "Goiânia"),
    (185, "Santos"),
    (186, "Florianópolis"),
    (188, "Santiago"),
    (189, "Bogotá"),
    (190, "Guayaquil"),
    (191, "Asunción"),
    (192, "Lima"),
    (193, "Montevideo"),
    (194, "Caracas"),
    (195, "Dubai"),
    (196, "Amman"),
    (197, "Manama"),
    (198, "Doha"),
    (199, "Riyadh"),
    (200, "Damascus"),
    (201, "Tashkent"),
    (202, "Tehran"),
    (203, "Baghdad"),
    (204, "Mumbai"),
    (205, "Delhi"),
    (206, "Karachi"),
    (207, "Lahore"),
    (208, "Dhaka"),
    (209, "Bangkok"),
    (210, "Kuala Lumpur"),
    (211, "Singapore"),
    (212, "Jakarta"),
    (213, "Manila"),
    (214, "Ho Chi Minh"),
    (215, "Tokyo"),
    (216, "Yokohama"),
    (217, "Osaka"),
    (218, "Nagoya"),
    (219, "Sapporo"),
    (220, "Kobe"),
    (221, "Kyoto"),
    (222, "Fukuoka"),
    (223, "Kawasaki"),
    (224, "Saitama"),
    (225, "Hiroshima"),
    (226, "Sendai"),
    (227, "Niigata"),
    (228, "Shizuoka"),
    (229, "Kashiwa"),
    (230, "Iwata"),
    (231, "Tosu"),
    (232, "Kashima"),
    (234, "Shanghai"),
    (235, "Beijing"),
    (236, "Hong Kong"),
    (237, "Pyongyang"),
    (238, "Seoul"),
    (239, "Busan"),
    (240, "Sydney"),
    (241, "Melbourne"),
    (242, "Brisbane"),
    (243, "Auckland"),
    (244, "Brugge"),
    (245, "Motherwell"),
    (246, "Glasgow"),
    (247, "Farum"),
    (248, "Thessaloniki"),
    (249, "Pireas"),
    (250, "Vaslui"),
    (251, "Cluj-Napoca"),
    (252, "Kraków"),
];

/// A city's community name: its real name where one is known.
pub fn city_name(city: i64) -> &'static str {
    CITY_NAMES
        .iter()
        .find(|(id, _)| *id == city)
        .map_or(DEFAULT_COMMU_NAME, |(_, name)| name)
}

/// Members listed for a city's community. CHOSEN.
pub const DEFAULT_COMMU_LISTED: usize = 50;

const SET_DEFAULT_COMMU: &str = "CMD_SET_DEFAULT_COMMU";

/// The city a default community's id names, if it names one.
pub fn default_commu_city(commu_id: i64) -> Option<i64> {
    let city = commu_id.checked_sub(DEFAULT_COMMU_BASE)?;
    (0..DEFAULT_COMMU_CITIES).contains(&city).then_some(city)
}

/// A city community member's name: the one kept with their home city, or,
/// where that is empty, the name they were last selected under, or any
/// World community's roster that listed them.
///
/// The kept name can be empty, in records written while it was taken from a
/// selection this handler never sees: the bridge in front of it renders the
/// selection, and the chain renders a message through the first handler
/// that renders it. An empty name shows in the member list and the
/// contribution ranking as a blank row with a spinner (observed).
pub fn city_member_name(pid: i64, kept: &str) -> String {
    if !kept.is_empty() {
        return kept.to_string();
    }
    crate::bridge::selected_name(pid).unwrap_or_else(|| crate::pes2013_commu_stats::known_name(pid))
}

/// Search results per page. OBSERVED as the most the client accepts: its
/// handler refuses a `commu_list_num` above 20 (`0x562910`).
pub const SEARCH_PAGE: usize = 20;

/// The most communities the joined-list handler accepts (`0x562380`
/// refuses a `commu_num` above 3). OBSERVED.
pub const JOINED_MAX: usize = 3;

const YES: &str = "YES";
const NO: &str = "NO";

#[derive(Debug, Clone, Default)]
pub struct Pes2013Commu {
    enabled: bool,
    /// When set, only these commands are claimed. PES 2013 claims all of
    /// [`COMMANDS`]; an earlier title claims the ones whose request its own
    /// client sends with the same fields (`crate::pes2010_2012_community`).
    only: Option<&'static [&'static str]>,
    /// Where each player's home city is kept. See the module note.
    store: PlayerSettings,
    own: crate::bridge::OwnConnection,
    /// The title answered, where its records differ from PES 2013's.
    title: Option<pes_proto::Title>,
}

impl Pes2013Commu {
    /// For PES 2013 behind a World, keeping home cities in `store`.
    pub fn enabled(store: PlayerSettings) -> Self {
        Self {
            enabled: true,
            only: None,
            store,
            own: Default::default(),
            title: None,
        }
    }

    /// For `title` behind a World: PES 2013 as [`Self::enabled`], PES 2010 to
    /// PES 2012 for the commands in `crate::pes2010_2012_community`, any other
    /// title not at all.
    pub fn enabled_for(title: pes_proto::Title, store: PlayerSettings) -> Self {
        match title {
            pes_proto::Title::Pes2013 => Self::enabled(store),
            _ => match crate::pes2010_2012_community::commu_commands(title) {
                Some(only) => Self {
                    only: Some(only),
                    title: Some(title),
                    ..Self::enabled(store)
                },
                None => Self::disabled(),
            },
        }
    }

    /// PES 2011's own record, where it differs from PES 2013's
    /// (`crate::pes2011_commu`).
    fn own_title_render(&self, message: &Message) -> Option<KvMessage> {
        match self.title {
            Some(pes_proto::Title::Pes2011) => crate::pes2011_commu::render(message),
            Some(pes_proto::Title::Pes2012) => crate::pes2011_commu::render_2012(message),
            _ => None,
        }
    }

    /// Who is asking a community league command, for PES 2011 and PES 2012.
    fn league_who(
        &self,
        conn: Option<ConnId>,
        player: Option<i64>,
    ) -> Option<crate::pes2011_commu_league::Who> {
        let title = self
            .title
            .filter(|t| matches!(t, pes_proto::Title::Pes2011 | pes_proto::Title::Pes2012))?;
        let commu = conn.and_then(crate::pes2013_commu_reads::current_of);
        Some(crate::pes2011_commu_league::Who {
            title,
            player: player.unwrap_or(0),
            commu,
            owner: commu.and_then(crate::pes2013_commu_reads::owner_of),
            now: crate::pes2013_match::now(),
        })
    }

    /// Book a finished match for the league its players are in, on PES 2011
    /// and PES 2012.
    fn book_league(&self, conn: ConnId, message: &Message) {
        let Message::MatchResult {
            reason,
            score,
            home: Some(home),
            away: Some(away),
            ..
        } = message
        else {
            return;
        };
        if matches!(reason, pes_world::command::MatchEndReason::Abnormal) {
            return;
        }
        let (Some(who), Some(player)) = (
            self.league_who(Some(conn), None),
            crate::bridge::selected_profile(conn).map(pid),
        ) else {
            return;
        };
        let is_home = pid(*home) == player;
        let (goals, conceded) = if is_home {
            (score.home, score.away)
        } else {
            (score.away, score.home)
        };
        if is_home || pid(*away) == player {
            crate::pes2011_commu_ranks::note_result(
                conn,
                is_home,
                i64::from(goals),
                i64::from(conceded),
            );
        }
        let Some(commu) = who.commu else { return };
        if crate::pes2011_commu_league::book(
            &self.store,
            commu,
            player,
            crate::pes2011_commu_league::Finished {
                home: pid(*home),
                away: pid(*away),
                home_pts: i64::from(score.home),
                away_pts: i64::from(score.away),
            },
            who.now,
        )
        .is_some()
        {
            crate::pes2011_commu_league::mark_unsaved(player);
        }
    }

    /// Whether this handler takes `request`.
    fn claims(&self, request: &KvMessage) -> bool {
        self.enabled
            && self
                .only
                .is_none_or(|only| request.command().is_some_and(|c| only.contains(&c)))
    }

    /// Claims nothing: another title, or no World to route to.
    pub fn disabled() -> Self {
        Self::default()
    }

    /// The connection a locally answered read is for.
    pub fn with_connection(mut self, own: crate::bridge::OwnConnection) -> Self {
        self.own = own;
        self
    }

    /// The home city `pid` chose, if any.
    pub fn city_of(&self, pid: i64) -> Option<i64> {
        self.store
            .field(pid, DEFAULT_COMMU_KEY, "city_id")?
            .parse()
            .ok()
    }

    /// Every player who chose `city`, by pid.
    fn residents(&self, city: i64) -> Vec<(i64, String)> {
        self.store
            .records(DEFAULT_COMMU_KEY)
            .into_iter()
            .filter(|(_, f)| {
                f.iter()
                    .any(|(k, v)| k == "city_id" && v.parse() == Ok(city))
            })
            .map(|(pid, f)| {
                let kept = f
                    .iter()
                    .find(|(k, _)| k == "name")
                    .map(|(_, v)| v.as_str())
                    .unwrap_or_default();
                (pid, city_member_name(pid, kept))
            })
            .collect()
    }

    /// A city's community as a record, every field the parser at `0x59e910`
    /// reads.
    fn default_record(&self, city: i64) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_num("commu_id", DEFAULT_COMMU_BASE + city);
        m.set_text("commu_name", city_name(city));
        m.set_text("commu_type", "DEFAULT_COMMU");
        m.set_text("password", "");
        m.set_text("lang", "ANY");
        m.set_num("owner_pid", 0);
        m.set_text("owner_name", "");
        // OBSERVED (2026-10-13): for a home city the client reads
        // `category_id` as the city id and shows that city's country as the
        // card's Location ("BELGIUM" for 244); 0 leaves Location empty.
        m.set_num("category_id", city);
        m.set_text("commu_description", "");
        m.set_text("commu_card_open_level", "MEMBER_ALL");
        m.set_num("member_num", self.residents(city).len() as i64);
        m.set_num("login_member_num", 0);
        standing(&mut m);
        crate::pes2013_commu_reads::fill_record(&self.store, &mut m);
        m
    }

    /// Keep the asker's name with their home city when it was kept empty,
    /// so the other members see it after a restart too.
    fn name_home_city(&self, conn: ConnId, player: i64) -> Option<Command> {
        let city = self.city_of(player)?;
        if self
            .store
            .field(player, DEFAULT_COMMU_KEY, "name")
            .is_some_and(|n| !n.is_empty())
        {
            return None;
        }
        let name = crate::bridge::selected_name(player)?;
        let fields = player_settings::fields(&[("city_id", city.to_string()), ("name", name)]);
        self.store
            .save(player, DEFAULT_COMMU_KEY, fields.clone())
            .then(|| Command::SaveProfileData {
                conn,
                key: DEFAULT_COMMU_KEY.to_string(),
                fields,
            })
    }

    /// The asker's city community, when the request is about one.
    fn about_a_city(&self, request: &KvMessage) -> Option<i64> {
        match request.command()? {
            "CMD_GET_COMMU_INFO" | "CMD_GET_COMMU_MEMBERLIST" | "CMD_WITHDRAW_COMMU" => {
                default_commu_city(number(request, "commu_id")?)
            }
            _ => None,
        }
    }
}

impl ContextHandler for Pes2013Commu {
    fn context(&self) -> Context {
        Context::Lobby
    }

    fn commands(&self) -> &'static [&'static str] {
        if self.enabled {
            self.only.unwrap_or(COMMANDS)
        } else {
            &[]
        }
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        use crate::pes2013_commu_reads as reads;
        // The replies are PES 2013's, read from its client; an earlier
        // title's own reply parsers are not read (INFERRED to match).
        if self.only.is_some() {
            return self
                .commands()
                .contains(&command)
                .then_some(Fidelity::Partial);
        }
        if self.enabled && reads::COMMANDS.contains(&command) {
            return Some(if reads::EMPTY_FOR_WANT_OF_STATE.contains(&command) {
                Fidelity::Partial
            } else {
                Fidelity::Full
            });
        }
        self.commands().contains(&command).then_some(Fidelity::Full)
    }

    fn routes_to_world(&self) -> bool {
        self.enabled
    }

    /// The home-city choice, and reads about a city's community.
    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        if !self.claims(request) {
            return None;
        }
        let ok = || envelope::reply_to(request, ResultCode::NoErr);
        if self.title == Some(pes_proto::Title::Pes2012) {
            if let Some(code) = pes2012_nothing_to_recommend(request.command()?) {
                let mut r = ok();
                r.set_text(envelope::RESULT, code);
                return Some(r);
            }
        }
        if request.command()? == SET_DEFAULT_COMMU {
            return Some(ok());
        }
        if let Some(who) = self.league_who(self.own.get(), self.own.player().map(pid)) {
            if let Some(reply) = crate::pes2011_commu_league::answer(&self.store, &who, request) {
                return Some(reply);
            }
            if let Some(reply) = crate::pes2011_commu_ranks::answer(&self.store, &who, request) {
                return Some(reply);
            }
            if let Some(reply) = crate::pes2011_commu_team::answer(&self.store, &who, request) {
                return Some(reply);
            }
            if let Some(reply) = crate::pes2011_commu_versus::answer(who.title, request) {
                return Some(reply);
            }
            if let Some(reply) = crate::pes2011_commu_challenge::answer(who.title, request) {
                return Some(reply);
            }
            if who.title == pes_proto::Title::Pes2012 {
                if let Some(reply) = crate::pes2012_commu_topics::answer(&self.store, &who, request)
                {
                    return Some(reply);
                }
            }
        }
        let city_record =
            |commu_id: i64| default_commu_city(commu_id).map(|city| self.default_record(city));
        let asker = crate::pes2013_commu_reads::Asker {
            conn: self.own.get(),
            player: self.own.player().map(pid),
            store: &self.store,
            city_record: &city_record,
        };
        if let Some(reply) = crate::pes2013_commu_reads::answer(request, &asker) {
            return Some(reply);
        }
        let city = self.about_a_city(request)?;
        let mut reply = ok();
        match request.command()? {
            "CMD_GET_COMMU_INFO" => {
                reply.set_list("commu_info", vec![self.default_record(city)]);
            }
            // The client's own name for leaving a default community
            // (`command-errors.txt`), which nobody can; a new city is chosen
            // with CMD_SET_DEFAULT_COMMU instead.
            "CMD_WITHDRAW_COMMU" => {
                reply.set_text(envelope::RESULT, "ERR_DEFAULTCOMMUNITY");
            }
            _ => {
                let me = self.own.player().map(pid);
                let members: Vec<_> = self
                    .residents(city)
                    .into_iter()
                    .take(DEFAULT_COMMU_LISTED)
                    .map(|(resident, name)| {
                        let mut m = KvMessage::new();
                        m.set_num("pid", resident);
                        m.set_text("npid", "");
                        m.set_text("name", &name);
                        m.set_text("contribution_prize", "NO_LEVEL");
                        m.set_num(
                            "team_match_nice_num",
                            crate::pes2013_teamrank::team_nices(&self.store, resident),
                        );
                        m.set_text("is_login", if Some(resident) == me { YES } else { NO });
                        m
                    })
                    .collect();
                reply.set_num("member_list_num", members.len() as i64);
                reply.set_list("member_list", members);
            }
        }
        Some(reply)
    }

    /// Keep the home city a player chose. Refused silently, as a save with no
    /// player is everywhere here, when the connection has selected nobody.
    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.claims(request) {
            return None;
        }
        let command = request.command()?;
        if let Some(who) =
            self.league_who(Some(conn), crate::bridge::selected_profile(conn).map(pid))
        {
            use crate::{pes2011_commu_league as league, pes2011_commu_team as team};
            let own =
                league::commands(who.title).contains(&command) || team::COMMANDS.contains(&command);
            if command == crate::pes2011_commu_ranks::MATCH_INFO {
                return crate::pes2011_commu_ranks::apply_info(&self.store, &who, conn, request)
                    .map(|fields| Command::SaveProfileData {
                        conn,
                        key: crate::pes2011_commu_ranks::STATS_KEY.to_string(),
                        fields,
                    });
            }
            if who.title == pes_proto::Title::Pes2012
                && crate::pes2012_commu_topics::COMMANDS.contains(&command)
            {
                return crate::pes2012_commu_topics::apply(&self.store, &who, request).map(
                    |fields| Command::SaveProfileData {
                        conn,
                        key: crate::pes2012_commu_topics::KEY.to_string(),
                        fields,
                    },
                );
            }
            let changed = own
                .then(|| {
                    league::apply(&self.store, &who, request)
                        .or_else(|| team::apply(&self.store, &who, request))
                })
                .flatten();
            // Only on commands with no World effect of their own, since the
            // chain runs the first side effect only.
            let readonly = matches!(command, "CMD_GET_JOINEDCOMMULIST" | "CMD_GET_COMMU_INFO");
            let kept = changed
                .inspect(|_| {
                    league::take_unsaved(&self.store, who.player);
                })
                .or_else(|| {
                    (own || readonly)
                        .then(|| league::take_unsaved(&self.store, who.player))
                        .flatten()
                });
            if kept.is_some() || own {
                return kept.map(|fields| Command::SaveProfileData {
                    conn,
                    key: league::KEY.to_string(),
                    fields,
                });
            }
        }
        // PES 2011's Community Match lists the rooms of the community made
        // current, with no block joined first (OBSERVED, 2026-10-15), so the
        // current community is also the lobby the room commands run in.
        // The reply stays the handler's own.
        // PES 2012 is INFERRED to do the same: its community menu has the
        // same Community Match entry, not yet driven.
        if matches!(
            self.title,
            Some(pes_proto::Title::Pes2011 | pes_proto::Title::Pes2012)
        ) {
            match command {
                crate::pes2013_commu_reads::SET_CURRENT => {
                    return community(request)
                        .map(|group| Command::EnterGroupLobby { conn, group });
                }
                crate::pes2013_commu_reads::RESET_CURRENT => {
                    return Some(Command::LeaveGroupLobby { conn });
                }
                _ => {}
            }
        }
        // A versus record a match changed is stored with the player's next
        // community command; the HTTP side reads the in-memory copy at once.
        // Only on this handler's own commands, since the first side effect in
        // the chain is the only one that runs.
        if command != SET_DEFAULT_COMMU && COMMANDS.contains(&command) {
            let player = crate::bridge::selected_profile(conn).map(pid)?;
            if crate::pes2013_commu_stats::take_unsaved(player) {
                let fields = self
                    .store
                    .get(player, crate::pes2013_commu_stats::VERSUS_KEY)?;
                return Some(Command::SaveProfileData {
                    conn,
                    key: crate::pes2013_commu_stats::VERSUS_KEY.to_string(),
                    fields,
                });
            }
            return self.name_home_city(conn, player);
        }
        if command != SET_DEFAULT_COMMU {
            return None;
        }
        let city = number(request, "city_id").filter(|c| (0..DEFAULT_COMMU_CITIES).contains(c))?;
        let player = crate::bridge::selected_profile(conn).map(pid)?;
        let name = crate::bridge::selected_name(player).unwrap_or_default();
        let fields = player_settings::fields(&[("city_id", city.to_string()), ("name", name)]);
        self.store
            .save(player, DEFAULT_COMMU_KEY, fields.clone())
            .then(|| Command::SaveProfileData {
                conn,
                key: DEFAULT_COMMU_KEY.to_string(),
                fields,
            })
    }

    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.claims(request) || self.about_a_city(request).is_some() {
            return None;
        }
        if self.title == Some(pes_proto::Title::Pes2012)
            && pes2012_nothing_to_recommend(request.command()?).is_some()
        {
            return None;
        }
        if let Some(who) =
            self.league_who(Some(conn), crate::bridge::selected_profile(conn).map(pid))
        {
            if let Some(request) =
                crate::pes2011_commu_challenge::request(&self.store, &who, request)
            {
                return Some(Command::MemberChallenge { conn, request });
            }
        }
        let describe = |view| {
            let select = match community(request) {
                Some(id) => GroupSelect::Ids(vec![id]),
                None => GroupSelect::Own,
            };
            Command::DescribeGroups { conn, select, view }
        };
        Some(match request.command()? {
            "CMD_CREATE_COMMU" => Command::FoundGroup {
                conn,
                name: request.text("commu_name").unwrap_or_default().to_string(),
                comment: request
                    .text("commu_description")
                    .unwrap_or_default()
                    .to_string(),
            },
            "CMD_GET_COMMU_INFO" => describe(GroupView::Info),
            "CMD_GET_COMMU_MEMBERLIST" | crate::pes2011_commu::MEMBER_LIST => {
                describe(GroupView::Roster)
            }
            "CMD_GET_JOINEDCOMMULIST" => Command::DescribeGroups {
                conn,
                select: GroupSelect::Own,
                view: GroupView::Summaries,
            },
            "CMD_SEARCH_COMMU" => Command::DescribeGroups {
                conn,
                select: GroupSelect::Search {
                    name: request.text("keyword").unwrap_or_default().to_string(),
                    recruiting_only: false,
                    joined_only: false,
                    offset: number(request, "index").unwrap_or(0).max(0) as usize,
                    limit: SEARCH_PAGE,
                },
                view: GroupView::Listing,
            },
            // A community that does not parse is one that does not exist,
            // which the World refuses under the client's own name for it.
            "CMD_JOIN_COMMU" => Command::JoinGroup {
                conn,
                group: community(request).unwrap_or(GroupId(0)),
            },
            // PES 2013 sends a `plist`, PES 2012 one `pid` (READ, `0x61c420`).
            "CMD_GET_COMMU_CARD" => Command::DescribeGroupOf {
                conn,
                profiles: {
                    let mut profiles = player_settings::numbers_of(request, "plist");
                    profiles.extend(number(request, "pid"));
                    profiles.into_iter().map(|p| ProfileId(p as i32)).collect()
                },
            },
            _ => return None,
        })
    }

    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        if !self.enabled {
            return Vec::new();
        }
        if let Some(m) = self.own_title_render(message) {
            return vec![m];
        }
        render(message, None).into_iter().collect()
    }

    /// As [`Self::render_world`], with the recipient's own city community
    /// first in its joined list.
    fn render_world_for(&self, conn: ConnId, message: &Message) -> Vec<KvMessage> {
        if !self.enabled {
            return Vec::new();
        }
        // Observed on the way past, never rendered: who is in each community
        // and each finished match, for the versus results served over HTTP.
        if let (Message::MemberChallenge(notice), Some(title)) = (message, self.title) {
            let me = crate::bridge::selected_profile(conn).map(pid);
            return crate::pes2011_commu_challenge::render(&self.store, title, me, notice);
        }
        crate::pes2013_commu_stats::observe(message);
        // And the id `CMD_GET_MATCHID` reports after it; see
        // `crate::pes2013_match::note_result`.
        crate::pes2013_match::note_result(conn, message);
        if matches!(message, Message::MatchResult { .. }) {
            self.book_league(conn, message);
            if let Some(player) = crate::bridge::selected_profile(conn) {
                crate::pes2013_commu_stats::book(&self.store, pid(player), message);
                let now = crate::pes2013_match::now();
                crate::pes2013_commu_completion::book(&self.store, pid(player), message, now);
            }
        }
        if let Some(mut m) = self.own_title_render(message) {
            crate::pes2011_commu_league::fill_counts(&self.store, &mut m);
            crate::pes2013_commu_reads::note_membership(conn, message);
            return vec![m];
        }
        let city = match message {
            Message::GroupRecords {
                view: GroupView::Summaries,
                ..
            } => {
                let selected = crate::bridge::selected_profile(conn);
                let city = selected.and_then(|p| self.city_of(pid(p)));
                tracing::debug!(
                    ?conn,
                    ?selected,
                    ?city,
                    "joined list: the home city looked up"
                );
                city.map(|city| self.default_record(city))
            }
            // A player in no World group still has a home city to show, unless
            // it is the asker's own: the card exists only to recommend a
            // community after a match (see the module docs), and the client
            // does not check whether the asker is already in it.
            Message::GroupCard {
                profile: Some(profile),
                group: None,
                ..
            } => {
                let own = crate::bridge::selected_profile(conn).and_then(|p| self.city_of(pid(p)));
                self.city_of(pid(*profile))
                    .filter(|city| Some(*city) != own)
                    .map(|city| self.default_record(city))
            }
            _ => None,
        };
        let mut out: Vec<KvMessage> = render(message, city).into_iter().collect();
        crate::pes2013_commu_reads::note_membership(conn, message);
        for reply in &mut out {
            crate::pes2013_commu_reads::fill_records(&self.store, reply);
            crate::pes2013_commu_reads::remember_records(reply);
            crate::pes2013_commu_reads::remember_joined(conn, reply);
        }
        // Each member's team-rank votes, which the World does not keep.
        if matches!(
            message,
            Message::GroupRecords {
                view: GroupView::Roster,
                ..
            }
        ) {
            for reply in &mut out {
                let Some(members) = reply.list("member_list").map(<[KvMessage]>::to_vec) else {
                    continue;
                };
                let counted = members
                    .into_iter()
                    .map(|mut m| {
                        let votes = m
                            .num("pid")
                            .map_or(0, |p| crate::pes2013_teamrank::team_nices(&self.store, p));
                        m.set_num("team_match_nice_num", votes);
                        m
                    })
                    .collect();
                reply.set_list("member_list", counted);
            }
        }
        out
    }

    fn renders_per_connection(&self) -> bool {
        self.enabled
    }

    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        if !self.enabled {
            return UNCORRELATED;
        }
        let command = match message {
            Message::GroupRecords {
                view: GroupView::Roster,
                ..
            } if self.title == Some(pes_proto::Title::Pes2011) => {
                Some(crate::pes2011_commu::MEMBER_LIST)
            }
            Message::MemberChallenge(notice) => {
                Some(crate::pes2011_commu_challenge::command_of(notice))
            }
            _ => answers(message),
        };
        command.and_then(|c| parked.get(c)).unwrap_or(UNCORRELATED)
    }
}

/// A number the request may carry as a number or as text.
fn number(request: &KvMessage, key: &str) -> Option<i64> {
    request
        .num(key)
        .or_else(|| request.text(key)?.trim().parse().ok())
}

/// The community a request names. `commu_id` is sent as a number (the
/// builders use the numeric setter `0x5897a0`), read as text too.
fn community(request: &KvMessage) -> Option<GroupId> {
    number(request, "commu_id").map(|n| GroupId(n as i32))
}

/// PES 2012's community recommendation after login, answered with nothing to
/// recommend. READ (2026-10-15, from the client): `CMD_GET_COMMU_INDUCEMENT`
/// (reply handler `0x623df0`) runs with the error dialog off, so any result
/// but `NOERR` moves on silently, while `NOERR` always shows the dialog,
/// empty when no record parses (OBSERVED: a blank community with 0 members).
/// The name is the command's own entry in the client's error table.
/// `CMD_GET_COMMU_CARD` is answered from the World; see
/// `docs/pes2012-commu-card.md`.
fn pes2012_nothing_to_recommend(command: &str) -> Option<&'static str> {
    match command {
        "CMD_GET_COMMU_INDUCEMENT" => Some("ERR_COMMUNOTEXIST"),
        _ => None,
    }
}

fn answers(message: &Message) -> Option<&'static str> {
    Some(match message {
        Message::GroupRecords { view, .. } => match view {
            GroupView::Info => "CMD_GET_COMMU_INFO",
            GroupView::Roster => "CMD_GET_COMMU_MEMBERLIST",
            GroupView::Summaries => "CMD_GET_JOINEDCOMMULIST",
            GroupView::Listing => "CMD_SEARCH_COMMU",
            GroupView::Settings => return None,
        },
        Message::GroupEntered { .. } => "CMD_JOIN_COMMU",
        Message::GroupCard { .. } => "CMD_GET_COMMU_CARD",
        Message::Rejected { operation, .. } => refused_command(*operation)?,
        _ => return None,
    })
}

/// The command a refused group operation answers, for the ones this title
/// sends. Creation, leaving, disbanding and expelling are routed by
/// [`crate::bridge`]; their refusals are named here so they carry the
/// client's own error names.
fn refused_command(operation: Operation) -> Option<&'static str> {
    Some(match operation {
        Operation::CreateGroup => "CMD_CREATE_COMMU",
        Operation::JoinGroup => "CMD_JOIN_COMMU",
        Operation::LeaveGroup => "CMD_WITHDRAW_COMMU",
        Operation::DisbandGroup => "CMD_DEL_COMMU",
        Operation::KickFromGroup => "CMD_DEL_COMMU_MEMBER",
        _ => return None,
    })
}

/// The client's name for a refusal. The names are OBSERVED in the client's
/// per-command error tables (`corpus/pes2013/reference/command-errors.txt`);
/// the mapping is CHOSEN.
fn result_for(operation: Operation, reason: Reject) -> &'static str {
    match reason {
        Reject::NoSuchGroup => "ERR_COMMUNOTEXIST",
        Reject::AlreadyInGroup => "ERR_TOOMANYCOMMU",
        Reject::GroupFull => "ERR_COMMUNITYISFULL",
        Reject::NotLeader => "ERR_NOTCOMMUOWNER",
        Reject::NotInGroup if operation == Operation::DisbandGroup => "ERR_NOTCOMMUOWNER",
        Reject::NotInGroup => "ERR_PLAYERNOTINCOMMU",
        Reject::LeaderMustHandOver | Reject::CannotTargetSelf => "ERR_COMMUNITY_PLAYERISCOMMUOWNER",
        Reject::GroupNameTaken => "ERR_ALREADYEXISTS",
        Reject::NotAuthenticated | Reject::NoProfileSelected => "ERR_NOPLAYER",
        _ => ResultCode::Refused.as_str(),
    }
}

fn reply(command: &str, result: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::RESULT, result);
    m
}

/// `city` is the recipient's own city community, which leads its joined list.
fn render(message: &Message, city: Option<KvMessage>) -> Option<KvMessage> {
    let command = answers(message)?;
    let ok = ResultCode::NoErr.as_str();
    Some(match message {
        Message::Rejected { operation, reason } => reply(command, result_for(*operation, *reason)),
        Message::GroupRecords {
            view: GroupView::Info,
            groups,
            ..
        } => match groups.first() {
            Some(group) => {
                let mut m = reply(command, ok);
                m.set_list("commu_info", vec![record(group)]);
                m
            }
            None => reply(command, "ERR_COMMUNOTEXIST"),
        },
        Message::GroupRecords {
            view: GroupView::Roster,
            groups,
            ..
        } => match groups.first() {
            Some(group) => {
                let mut m = reply(command, ok);
                // Every list reader of the community service refuses a count
                // above 100 (OBSERVED, `crate::pes2013_commu_reads`); the
                // member list's own bound is INFERRED to be the same. An
                // uncapped roster is what the R3 window would choke on.
                let members: Vec<_> = group
                    .members
                    .iter()
                    .take(crate::pes2013_commu_reads::LIST_MAX)
                    .map(|row| member(row, group.online.contains(&row.profile)))
                    .collect();
                m.set_num("member_list_num", members.len() as i64);
                m.set_list("member_list", members);
                m
            }
            None => reply(command, "ERR_COMMUNOTEXIST"),
        },
        Message::GroupRecords {
            view: GroupView::Summaries,
            groups,
            ..
        } => {
            let mut m = reply(command, ok);
            let joined: Vec<_> = city
                .into_iter()
                .chain(groups.iter().map(record))
                .take(JOINED_MAX)
                .collect();
            m.set_num("commu_num", joined.len() as i64);
            m.set_list("clist", joined);
            m
        }
        Message::GroupRecords {
            view: GroupView::Listing,
            groups,
            total,
            ..
        } => {
            let mut m = reply(command, ok);
            let found: Vec<_> = groups.iter().take(SEARCH_PAGE).map(record).collect();
            m.set_num("commu_list_num", found.len() as i64);
            m.set_num("total_found_num", *total as i64);
            m.set_list("commu_list", found);
            m
        }
        Message::GroupCard {
            profile,
            name,
            group,
        } => {
            let community = match (group, city) {
                (Some(g), _) => card_community(&record(g)),
                (None, Some(city)) => card_community(&city),
                (None, None) => return Some(reply(command, "ERR_DATANOTFOUND")),
            };
            let Some(profile) = profile else {
                return Some(reply(command, "ERR_DATANOTFOUND"));
            };
            let mut m = reply(command, ok);
            m.set_record("commu_info", community);
            m.set_text("pname", name.as_str());
            m.set_num("pid", pid(*profile));
            m.set_num("xuid", 0);
            m
        }
        _ => reply(command, ok),
    })
}

fn pid(profile: ProfileId) -> i64 {
    i64::from(profile.0 as u32)
}

/// One community record, every field the parser at `0x59e910` reads, in its
/// order.
fn record(group: &GroupRecord) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("commu_id", i64::from(group.group.id.0));
    m.set_text("commu_name", &group.group.name);
    m.set_text("commu_type", "OWNER_COMMU");
    m.set_text("password", "");
    m.set_text("lang", "ANY");
    m.set_num(
        "owner_pid",
        group.leader.as_ref().map_or(0, |l| pid(l.profile)),
    );
    m.set_text(
        "owner_name",
        group.leader.as_ref().map_or("", |l| l.name.as_str()),
    );
    m.set_num("category_id", 0);
    m.set_text("commu_description", &group.group.comment);
    m.set_text("commu_card_open_level", "MEMBER_ALL");
    m.set_num("member_num", group.members.len() as i64);
    m.set_num("login_member_num", group.online.len() as i64);
    standing(&mut m);
    m
}

/// The five fields of a community the card reader `0x638e60` takes, out of a
/// full community record.
fn card_community(full: &KvMessage) -> KvMessage {
    let mut m = KvMessage::new();
    for key in [
        "commu_id",
        "commu_name",
        "lang",
        "member_num",
        "commu_description",
    ] {
        if let Some(value) = full.get(key) {
            match value {
                pes_proto::KvValue::Number(n) => m.set_num(key, *n),
                pes_proto::KvValue::Text(t) => m.set_text(key, t),
                _ => continue,
            };
        }
    }
    m
}

/// The division, rank and match counts a community record ends with, at the
/// lowest value the client accepts. A record on its way out is filled in from
/// the standings (`crate::pes2013_commu_reads::fill_record`) once the
/// community is known there.
fn standing(m: &mut KvMessage) {
    m.set_text("commu_division", "DIVISION_NO");
    for key in [
        "commu_total_rank",
        "complete_num",
        "one_free_match_num",
        "team_free_match_num",
        "team_rank_match_num",
        "win_average",
    ] {
        m.set_num(key, 0);
    }
}

/// One `member_list` element, as the parser at `0x59a960` reads it.
fn member(row: &GroupMember, online: bool) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("pid", pid(row.profile));
    m.set_text("npid", "");
    m.set_text("name", row.name.as_str());
    m.set_text("contribution_prize", "NO_LEVEL");
    m.set_num("team_match_nice_num", 0);
    m.set_text("is_login", if online { YES } else { NO });
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command)
            .set_num(envelope::RQID, 3);
        m
    }

    #[test]
    fn disabled_it_claims_and_renders_nothing() {
        let off = Pes2013Commu::disabled();
        assert!(off
            .world_command(ConnId(1), &request("CMD_GET_COMMU_INFO"))
            .is_none());
        assert!(off
            .render_world(&Message::GroupEntered { group: GroupId(1) })
            .is_empty());
    }

    #[test]
    fn a_community_is_named_by_number_or_by_text() {
        let on = Pes2013Commu::enabled(Default::default());
        for value in [
            pes_proto::kv::KvValue::Number(7),
            pes_proto::kv::KvValue::Text("7".into()),
        ] {
            let mut r = request("CMD_JOIN_COMMU");
            match value {
                pes_proto::kv::KvValue::Number(n) => r.set_num("commu_id", n),
                pes_proto::kv::KvValue::Text(t) => r.set_text("commu_id", &t),
                _ => unreachable!(),
            };
            assert_eq!(
                on.world_command(ConnId(1), &r),
                Some(Command::JoinGroup {
                    conn: ConnId(1),
                    group: GroupId(7)
                })
            );
        }
    }

    #[test]
    fn every_command_is_one_the_client_sends() {
        let names = include_str!("../../../corpus/pes2013/reference/command-names.txt");
        // PES 2012's own commands are named by PES 2012's client.
        let names_2012 = include_str!("../../../corpus/pes2012/reference/command-names.txt");
        for command in COMMANDS {
            let names = if crate::pes2013_commu_reads::PES2012_ONLY.contains(command) {
                names_2012
            } else {
                names
            };
            assert!(names.lines().any(|l| l.trim() == *command), "{command}");
        }
    }

    #[test]
    fn a_refusal_carries_the_clients_own_name() {
        let on = Pes2013Commu::enabled(Default::default());
        let out = on.render_world(&Message::Rejected {
            operation: Operation::JoinGroup,
            reason: Reject::GroupFull,
        });
        assert_eq!(out[0].command(), Some("CMD_JOIN_COMMU"));
        assert_eq!(out[0].text("result"), Some("ERR_COMMUNITYISFULL"));
    }
    fn roster_of(n: i32) -> Message {
        use pes_world::groups::{Group, GroupRole};
        let row = |i: i32| GroupMember {
            profile: ProfileId(i),
            name: pes_world::model::Name::new(format!("p{i}")),
            role: if i == 1 {
                GroupRole::Leader
            } else {
                GroupRole::Member
            },
            division: 1,
            rating: 1000,
            lobby: None,
            lobby_name: String::new(),
        };
        let members: Vec<_> = (1..=n).map(row).collect();
        Message::GroupRecords {
            view: GroupView::Roster,
            groups: vec![GroupRecord {
                group: Group::restored(GroupId(1), "Big".into(), pes_world::ids::UserId(1)),
                leader: members.first().cloned(),
                members,
                online: Vec::new(),
                stats: Default::default(),
            }],
            total: 1,
            offset: 0,
        }
    }

    /// The R3 window asks for the member list of a community of any size, and
    /// the client refuses a list of more than 100.
    #[test]
    fn a_roster_past_a_hundred_members_is_cut_to_what_the_client_reads() {
        let on = Pes2013Commu::enabled(Default::default());
        let out = on.render_world(&roster_of(150));
        let reply = &out[0];
        assert_eq!(reply.text("result"), Some("NOERR"));
        assert_eq!(reply.num("member_list_num"), Some(100));
        let list = reply.list("member_list").expect("member_list");
        assert_eq!(list.len(), 100);
        assert_eq!(list[0].num("pid"), Some(1), "the leader stays first");

        let small = on.render_world(&roster_of(3));
        assert_eq!(small[0].num("member_list_num"), Some(3));
    }

    #[test]
    fn a_city_without_a_known_name_keeps_the_open_community_name() {
        let on = Pes2013Commu::enabled(Default::default());
        let record = on.default_record(1000);
        assert_eq!(record.text("commu_name"), Some(DEFAULT_COMMU_NAME));
        assert_eq!(city_name(1000), DEFAULT_COMMU_NAME);
        assert_eq!(city_name(0), DEFAULT_COMMU_NAME);
    }

    #[test]
    fn a_home_city_is_named_by_the_clients_city_table() {
        let on = Pes2013Commu::enabled(Default::default());
        assert_eq!(on.default_record(3).text("commu_name"), Some("London"));
        assert_eq!(on.default_record(244).text("commu_name"), Some("Brugge"));
        assert_eq!(on.default_record(244).num("category_id"), Some(244));
        assert_eq!(city_name(252), "Krak\u{f3}w");
        assert_eq!(CITY_NAMES.len(), 242);
        let mut ids: Vec<_> = CITY_NAMES.iter().map(|(id, _)| *id).collect();
        ids.dedup();
        assert_eq!(ids.len(), CITY_NAMES.len(), "ids are unique and sorted");
        assert!(CITY_NAMES
            .iter()
            .all(|(_, n)| !n.is_empty() && *n == n.trim()));
    }
}
