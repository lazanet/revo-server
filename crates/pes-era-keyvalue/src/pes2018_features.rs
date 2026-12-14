//! PES 2018's replies for the commands no neighbouring title's handler answers
//! beyond the acknowledgement.
//!
//! A PES 2018 reply decoder walks the reply map by key and leaves a field it
//! does not find at the constructor's default (READ,
//! the PES 2018 decompile). Each command here is answered with
//! every top-level field its decoder reads, in the type it reads
//! (`corpus/pes2018/reference/decoder-types.txt`), holding what this server
//! has: a count of 0 beside an empty list for a feature it does not host, a
//! flag of `NO`, an id echoed from the request.
//!
//! Two commands carry real player data. `CMD_GET_QUICKMATCHOPTION` reads back
//! the six filter strings `CMD_SET_QUICKMATCHOPTION` sent, per player, in the
//! same store the other saved settings use.
//!
//! Labels: the field names and types are READ from the decoders. Which of a
//! decoder's names sit at the top level and which inside a record or list
//! element is INFERRED from the order the extractor lists them (a container
//! first, its members after) and from the sibling titles' handlers; no
//! PES 2018 client has been seen decoding these replies. Every default value
//! is CHOSEN, since nothing establishes Konami's.
//!
//! The spec language of [`SHAPES`] is one token per field, separated by
//! spaces: `n:name` or `n:name=7` a number, `t:name` or `t:name=NO` text,
//! `a:name` an empty number array, `l:name` an empty list of records,
//! `e:name` a number copied from the request (0 when absent), and
//! `r:name{...}` a record holding the tokens inside the braces.

use pes_proto::{KvMessage, Title};
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::player_settings::{self, PlayerSettings};
use crate::service::{ContextHandler, Fidelity};

const GET_QUICKMATCHOPTION: &str = "CMD_GET_QUICKMATCHOPTION";
const SET_QUICKMATCHOPTION: &str = "CMD_SET_QUICKMATCHOPTION";
const SET_GP_ACHIEVEMENT: &str = crate::pes2021_settings::SET_GP_ACHIEVEMENT;

/// The settings key of a player's quick match filters. CHOSEN.
pub const QUICKMATCH_KEY: &str = "pes2018.quickmatch";

/// The six filters, in the order the encoder writes them (READ, the schema's
/// `sends` of `CMD_SET_QUICKMATCHOPTION`). All are text.
const QUICKMATCH_FIELDS: [&str; 6] = [
    "is_pass_level",
    "rating_level",
    "ping_level",
    "team_class",
    "is_league",
    "is_team_power_lv",
];

/// Command, spec. See the module documentation for the spec language.
pub const SHAPES: &[(&str, &str)] = &[
    // Menu and notices.
    ("CMD_GET_URGENT_ANNOUNCEMENT", "t:is_announcement=NO"),
    (
        "CMD_GET_MAINTENANCE_INFO",
        "t:maintenance_warn=NO n:maintenance_time",
    ),
    ("CMD_GET_DMM_NOTIFICATION", "l:info_list n:info_list_num"),
    (
        "CMD_GET_PRIVATEINFOTITLELIST",
        "l:announce_info_list n:annnounce_info_list_num",
    ),
    (
        "CMD_GET_ONLINE_AD_FILE",
        "t:ad_banner_file_name t:ad_signage_file_name",
    ),
    ("CMD_GET_PLATFORM_SESSION", "n:data_size t:session"),
    ("CMD_GET_PLAYER_PARAMETERLIST", "t:param_playerlist"),
    (
        "CMD_GET_GAMERELAY_QUALITYCHECKLIST",
        "l:quality_check_data_list n:quality_check_data_num n:quality_threshold_1 \
         n:quality_threshold_2 l:quality_list n:quality_list_num",
    ),
    (
        "CMD_GET_MATCH_ANALYZE",
        "n:analyze_data_size l:analyze_data_list",
    ),
    ("CMD_START_STORE_TRANSACTION", "n:transaction_id"),
    // The player's own statistics and last picks.
    (
        "CMD_GET_HEROSTATS",
        "n:total_match_num t:is_current_match_win=NO t:is_current_match_lose=NO \
         n:division_match_num n:division_win_num n:myclub_division_match_num \
         n:myclub_division_win_num n:myclub_division_sim_match_num \
         n:myclub_division_sim_win_num n:total_win_num n:total_lose_num \
         n:total_goal_num n:total_lostgoal_num",
    ),
    (
        "CMD_GET_OFTEN_USED_TEAM_LIST",
        "a:used_team_id_list n:used_team_id_list_num n:last_used_team_id",
    ),
    (
        "CMD_GET_POSITION_RATING",
        "l:pos_rating_list n:total_position_rating n:total_position_match_num",
    ),
    ("CMD_GET_ROLE_RATING", "r:role_rating{}"),
    (
        "CMD_GET_RANDOMSELECTION_LOTTERY_LIST",
        "a:gameplayer_list n:gameplayer_list_num n:trade_num",
    ),
    (
        "CMD_GET_COOP_ASSIST_BEGINNER_BONUS",
        "t:is_bonus=NO n:gain_gp n:gp",
    ),
    // Lobby, rooms and matchmaking.
    (
        "CMD_GET_ROOM_BESTPLAYER",
        "r:position_best_player{} r:role_best_player{}",
    ),
    (
        "CMD_REQWATCH_BLOCK",
        "r:block{e:block_id n:block_user_count}",
    ),
    (
        "CMD_REQWATCHL_BLOCK_MATCH_LIST",
        "t:list_type n:list_num t:list_key_name l:list_data",
    ),
    (
        "CMD_REQWATCH_ROOM_XUIDONE_LIST",
        "n:list_size t:xuid_one_list",
    ),
    (
        "CMD_REQWATCH_ERROR_COOP_ROOM_TO_MATCHING",
        "t:is_error=NO t:error_kind",
    ),
    (
        "CMD_WATCH_ERROR_COOP_ROOM_TO_MATCHING",
        "t:is_error=NO t:error_kind",
    ),
    (
        "CMD_WATCH_MATCHING_CONDITION",
        "n:rating_min n:rating_max t:manner_min t:manner_max",
    ),
    (
        "CMD_WATCH_COOP_MATCHING_CONDITION",
        "t:manner_min t:manner_max n:coop_play_level_min n:coop_play_level_max \
         t:team_power_level_min t:team_power_level_max",
    ),
    ("CMD_WATCH_SERVERMATCHEND", "n:limit_time"),
    // Competitions of the PES 2013 kind.
    (
        "CMD_GET_COMPEV_MAINMENU_INFO",
        "r:compe_log{t:status l:match_history} n:cleared_count",
    ),
    (
        "CMD_GET_COMPLG_COMMENDATION_DATA",
        "t:compe_name t:name n:pid n:xuid t:xuid_one n:account_id t:online_id \
         t:is_valid_cache n:team_id t:team_name",
    ),
    ("CMD_GET_COMPLG_INFO", "r:compe_data{}"),
    (
        "CMD_GET_COMPLG_PLAYOFF_MATCH_NTL",
        "t:match_count n:match_table_num l:match_table",
    ),
    (
        "CMD_GET_COMPLG_PLAYOFF_RESULTS",
        "t:compe_name t:banner_file_name n:entry_count n:player_list_num l:player_list",
    ),
    (
        "CMD_GET_COMPLG_TEAM_DATA",
        "n:pid n:team_id t:team_name t:name n:xuid t:xuid_one n:account_id \
         t:online_id t:is_valid_cache n:member_num l:member",
    ),
    (
        "CMD_GET_COMPLG_TOURNAMENT",
        "t:match_count n:player_list_num l:player_list",
    ),
    (
        "CMD_WATCH_COMPLG_END",
        "t:end_kind t:is_disqualified=NO t:my_last_result",
    ),
    (
        "CMD_WATCH_COMPLG_END_MATCH",
        "n:win_pid t:end_kind t:is_pk=NO t:is_draw=NO t:is_degradeNum=NO",
    ),
    ("CMD_WATCH_COMPLG_END_PRE", "t:is_pre_end=NO"),
    (
        "CMD_WATCH_COMPLG_MATCH_START",
        "t:is_match_start=NO n:time_limit",
    ),
    (
        "CMD_WATCH_COMPLG_MATCH_START_TIME",
        "t:is_waiting_time=NO n:match_start_time",
    ),
    (
        "CMD_GET_PESLEAGUE_COMPE_PARTICIPATION_RIGHT",
        "l:participation_right",
    ),
    (
        "CMD_GET_PESLEAGUE_COMPE_REWARD_LIST",
        "l:reward_list n:reward_list_num",
    ),
    // myClub: wallet, shop and club records. No economy is hosted for this
    // title, so every balance is 0 and every list empty.
    ("CMD_CREATE_MYCLUB_STAFF", "l:staff_info_list"),
    (
        "CMD_EXTEND_MYCLUB_ITEM_GAMEPLAYER",
        "e:gameplayer_id n:extend_ticket n:contract_term",
    ),
    (
        "CMD_EXTEND_MYCLUB_TEAM_PLAYERMAX",
        "n:gp n:pes_point n:gameplayer_list_max n:next_extend_gp n:next_extend_pes_point \
         n:next_extend_discount_gp n:next_extend_discount_pes_point n:next_extend_discount_rate",
    ),
    (
        "CMD_EXTEND_MYCLUB_TEAM_SCOUTMAX",
        "n:gp n:pes_point n:scout_max n:next_extend_gp n:next_extend_pes_point \
         n:next_extend_discount_gp n:next_extend_discount_pes_point n:next_extend_discount_rate",
    ),
    ("CMD_FINISH_MYCLUB_SEASON", "n:player_extend_ticket_num"),
    (
        "CMD_GET_MYCLUB_ACHIEVEMENTLIST",
        "l:achievement_list n:achievement_list_num",
    ),
    (
        "CMD_GET_MYCLUB_ALL_COOP_MEMBER_LIST",
        "l:coop_memberlist n:coop_memberlist_num",
    ),
    (
        "CMD_GET_MYCLUB_AUCTION_PRICE_RANKING",
        "l:auction_price_ranking n:auction_price_ranking_num",
    ),
    (
        "CMD_GET_MYCLUB_AUCTION_REPORT_LIST",
        "l:auction_report_list n:total_auction_report_list_num",
    ),
    (
        "CMD_GET_MYCLUB_AUCTION_SCOUT_DETAIL",
        "r:auction_scout_detail{}",
    ),
    (
        "CMD_GET_MYCLUB_AUCTION_SCOUT_TENDER_USERINFOLIST",
        "l:auction_tender_userlist n:auction_tender_userlist_num",
    ),
    (
        "CMD_GET_MYCLUB_AUCTION_SUCCESSFUL_BID_INFO",
        "a:auction_successful_bid_list n:auction_successful_bid_list_num \
         n:best_bid_amount_price n:best_bid_amount_day n:average_bid_price",
    ),
    (
        "CMD_GET_MYCLUB_AUCTION_WATCH_LIST",
        "l:auction_info_list n:total_auction_info_list_num",
    ),
    (
        "CMD_GET_MYCLUB_AUCTION_WISH_LIST",
        "l:wish_info_list n:total_wish_info_list_num",
    ),
    (
        "CMD_GET_MYCLUB_CLOUDMATCH_BONUS",
        "r:cloud_bonus{} n:match_num n:win_num n:lose_num n:draw_num l:match_list \
         n:match_list_num",
    ),
    (
        "CMD_GET_MYCLUB_COACH_CONTRACT_NORMA",
        "n:current_point_division n:current_point_sim n:current_point_vscom \
         n:norma_point_division n:norma_point_sim n:norma_point_vscom t:is_contract_end=NO",
    ),
    (
        "CMD_GET_MYCLUB_COMMENTARY_INFO",
        "n:team_spirit_prematch n:team_power_level_prematch n:total_match_num \
         n:cont_win_num n:cont_win_max n:coach_match_num t:is_coach_norma_clear=NO \
         t:coach_extended=NO a:gameplayer_extended_list t:is_compe_winner=NO a:division_num \
         l:division_stats",
    ),
    (
        "CMD_GET_MYCLUB_CONFIRM_COOP_SQUAD",
        "r:my_team{} l:elected_myplayerlist n:elected_myplayerlist_num l:all_elected_playerlist",
    ),
    ("CMD_GET_MYCLUB_EVENT_FEED", "l:news_info"),
    (
        "CMD_GET_MYCLUB_GAMEPLAYER_EXPERIENCE",
        "l:exp_list n:exp_list_num",
    ),
    (
        "CMD_GET_MYCLUB_GAME_BONUS",
        "n:gain_gp n:gp l:special_match_bonus_list l:squad_bonus_item_list l:gp_bonus_list \
         n:gp_bonus_list_num n:gp_bonus_elected_myplayer_num n:base_gp t:game_res n:match_num \
         t:is_first_win=NO t:is_cpu_match_ss_trophy=NO",
    ),
    (
        "CMD_GET_MYCLUB_HISTORYLIST",
        "l:myclub_history_list n:myclub_history_list_num n:myclub_history_list_total e:index",
    ),
    (
        "CMD_GET_MYCLUB_INCREASED_COINLIST",
        "l:increased_pes_point_list n:increased_pes_point_list_num n:pes_point_buy \
         n:pes_point_free e:index n:increased_coin_list_total",
    ),
    ("CMD_GET_MYCLUB_IS_FIRST_AGENT_MULTIPLE", "t:is_first=NO"),
    ("CMD_GET_MYCLUB_IS_FIRST_MEMBERLIST", "t:is_first=NO"),
    ("CMD_GET_MYCLUB_ITEMLIST", "l:item_list n:item_list_num"),
    (
        "CMD_GET_MYCLUB_LOGIN_BONUS",
        "l:login_bonus_list n:login_bonus_list_num n:today_bonus_number t:is_bonus=NO",
    ),
    (
        "CMD_GET_MYCLUB_MARKET_SCOUTLIST",
        "l:agent_list n:agent_list_num",
    ),
    (
        "CMD_GET_MYCLUB_PRESENTLIST",
        "l:present_list n:present_list_num",
    ),
    (
        "CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST",
        "l:gameplayer_list n:gameplayer_list_num",
    ),
    (
        "CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT",
        "l:gameplayer_list n:gameplayer_list_num l:rate",
    ),
    (
        "CMD_GET_MYCLUB_PROCURABLE_SCOUTLIST_GAMEPLAYER",
        "l:agent_list n:agent_list_num",
    ),
    (
        "CMD_GET_MYCLUB_REFINE_SEARCH_AUCTION_LIST",
        "l:auction_info_list n:total_auction_info_list_num",
    ),
    (
        "CMD_GET_MYCLUB_RENTAL_GAMEPLAYERLIST",
        "l:rental_gameplayer_list",
    ),
    (
        "CMD_GET_MYCLUB_SERVER_ENV",
        "n:player_level_max a:player_level_need_exp a:license_out_player_list \
         a:license_out_coach_list",
    ),
    (
        "CMD_GET_MYCLUB_SPECIAL_COACH_DATA_LIST",
        "l:special_coach_list",
    ),
    (
        "CMD_GET_MYCLUB_SQUAD_BONUS_TARGET_PLAYERLIST",
        "a:gameplayer_id_list n:gameplayer_id_list_num n:need_player_num",
    ),
    (
        "CMD_GET_MYCLUB_SQUAD_GAMEPLAN",
        "n:gameplan_data_size t:gameplan_data",
    ),
    ("CMD_GET_MYCLUB_STAFF_LIST", "n:staff_list_num l:staff_list"),
    (
        "CMD_RECV_MYCLUB_ACHIEVEMENT_BONUS",
        "l:recv_achievement_list",
    ),
    (
        "CMD_RECV_MYCLUB_PRESENT",
        "l:receive_result_list n:receive_result_list_num",
    ),
    ("CMD_RENT_MYCLUB_GAMEPLAYER", "n:gp n:pes_point"),
    (
        "CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP",
        "l:refunded_gp_list",
    ),
    ("CMD_SELL_MYCLUB_SCOUT", "n:gain_gp n:gp"),
    ("CMD_SEND_MYCLUB_PROGRESS_STATUS", "t:next_status"),
    (
        "CMD_TENDER_MYCLUB_AUCTION_SCOUT",
        "r:auction_scout_detail{} n:gp",
    ),
    (
        "CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION",
        "r:auction_scout_detail{} n:gp",
    ),
    (
        "CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION_CANCEL",
        "r:auction_scout_detail{} n:gp n:gain_gp",
    ),
    ("CMD_USE_MYCLUB_ADAPTABILITY_RATE_ITEM", "r:coach{}"),
    ("CMD_USE_MYCLUB_ITEM_RECOVERY", "n:pes_point"),
    ("CMD_USE_MYCLUB_MANAGEMENT_ITEM", "r:coach{}"),
    (
        "CMD_USE_MYCLUB_SPECIAL_TRAINING_COACH_ITEM",
        "e:gameplayer_id n:exp_added",
    ),
    ("CMD_USE_MYCLUB_STAFF", "e:gameplayer_id n:exp_added"),
    ("CMD_USE_MYCLUB_TACTICAL_TRAINING", "l:gameplayer_list"),
    (
        "CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL",
        "r:update_auction_scout_detail{}",
    ),
];

/// Every command this handler answers.
const COMMANDS: &[&str] = &{
    let mut out = [""; SHAPES.len() + 3];
    let mut i = 0;
    while i < SHAPES.len() {
        out[i] = SHAPES[i].0;
        i += 1;
    }
    out[i] = GET_QUICKMATCHOPTION;
    out[i + 1] = SET_QUICKMATCHOPTION;
    out[i + 2] = SET_GP_ACHIEVEMENT;
    out
};

/// One parsed token of a spec.
enum Field<'a> {
    Num(&'a str, i64),
    Text(&'a str, &'a str),
    Array(&'a str),
    List(&'a str),
    Echo(&'a str),
    Record(&'a str, Vec<Field<'a>>),
}

/// The tokens of `spec`, from `at`, up to the closing brace of the record the
/// caller opened or the end.
fn parse<'a>(spec: &'a str, at: &mut usize) -> Vec<Field<'a>> {
    let bytes = spec.as_bytes();
    let mut out = Vec::new();
    while *at < bytes.len() {
        match bytes[*at] {
            b' ' => *at += 1,
            b'}' => {
                *at += 1;
                return out;
            }
            _ => {
                let start = *at;
                let mut end = start;
                while end < bytes.len() && !matches!(bytes[end], b' ' | b'{' | b'}') {
                    end += 1;
                }
                let token = &spec[start..end];
                *at = end;
                let (kind, rest) = token.split_at(2.min(token.len()));
                let (name, value) = rest.split_once('=').unwrap_or((rest, ""));
                out.push(match kind {
                    "n:" => Field::Num(name, value.parse().unwrap_or(0)),
                    "t:" => Field::Text(name, value),
                    "a:" => Field::Array(name),
                    "l:" => Field::List(name),
                    "e:" => Field::Echo(name),
                    _ => {
                        // `r:name{`: the brace follows the name directly.
                        debug_assert_eq!(kind, "r:", "unknown spec token {token}");
                        if bytes.get(*at) == Some(&b'{') {
                            *at += 1;
                        }
                        Field::Record(name, parse(spec, at))
                    }
                });
            }
        }
    }
    out
}

fn fill(into: &mut KvMessage, fields: &[Field<'_>], request: &KvMessage) {
    for field in fields {
        match field {
            Field::Num(name, v) => {
                into.set_num(name, *v);
            }
            Field::Text(name, v) => {
                into.set_text(name, v);
            }
            Field::Array(name) => {
                into.set_num_array(name, &[]);
            }
            Field::List(name) => {
                into.set_list(name, Vec::new());
            }
            Field::Echo(name) => {
                into.set_num(name, request.num(name).unwrap_or(0));
            }
            Field::Record(name, inner) => {
                let mut record = KvMessage::new();
                fill(&mut record, inner, request);
                into.set_record(name, record);
            }
        }
    }
}

/// The reply fields of `spec` on top of `reply`.
pub fn shaped(spec: &str, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
    let mut at = 0;
    let fields = parse(spec, &mut at);
    fill(&mut reply, &fields, request);
    reply
}

/// The spec of `command`, if it has one.
pub fn spec_of(command: &str) -> Option<&'static str> {
    SHAPES.iter().find(|(c, _)| *c == command).map(|(_, s)| *s)
}

/// The commands this answers for PES 2014: its relay quality list reads the
/// same fields as PES 2018's (`corpus/pes2014/reference/command-schema.txt`).
const PES2014_COMMANDS: &[&str] = &["CMD_GET_GAMERELAY_QUALITYCHECKLIST"];

/// The commands PES 2015's and PES 2016's images have that PES 2017's do not,
/// and no handler of PES 2017's chain claimed (READ,
/// `corpus/pes2015/reference/gap-report.txt`): the two myClub reads PES 2015
/// has beside the list of achievement bonuses, and two PES 2016 myClub commands
/// the image names without a codec class. The first two are answered with the
/// fields their decoders read at the top level (`corpus/pes201{5,6}/reference/command-schema.txt`)
/// empty; the others with the result alone. The chain title is PES 2017's, which
/// has none of these names, so the table claims nothing for PES 2017.
const PES2015_COMMANDS: &[&str] = &[
    "CMD_DELETE_MYCLUB_STAFF",
    "CMD_GET_MYCLUB_ACHIEVEMENT_BONUS",
    "CMD_GET_MYCLUB_GAMEPLAYER_RATE",
    "CMD_SET_MYCLUB_GAMEPLAYER_CONCEPT",
];

fn pes2015_spec(command: &str) -> Option<&'static str> {
    match command {
        "CMD_GET_MYCLUB_ACHIEVEMENT_BONUS" => {
            Some("l:achievement_bonus_list n:achievement_bonus_list_num")
        }
        "CMD_GET_MYCLUB_GAMEPLAYER_RATE" => Some("l:rate_list n:rate_list_num"),
        "CMD_DELETE_MYCLUB_STAFF" | "CMD_SET_MYCLUB_GAMEPLAYER_CONCEPT" => Some(""),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pes2018Features {
    active: bool,
    title: Title,
    store: PlayerSettings,
    identity: Option<crate::account::ConnectionIdentity>,
    /// Answers and keeps `CMD_SET_GP_ACHIEVEMENT`, whose reply this title
    /// reads (`all_gp`, `all_achievement_bit_array`).
    settings: crate::pes2021_settings::Pes2021Settings,
}

impl Pes2018Features {
    /// Answers for PES 2018, for PES 2014 the commands of
    /// [`PES2014_COMMANDS`], and for PES 2017's chain (PES 2015 and PES 2016)
    /// [`PES2015_COMMANDS`]; claims nothing for any other title.
    pub fn new(title: Title, store: PlayerSettings) -> Self {
        Self {
            active: matches!(title, Title::Pes2018 | Title::Pes2014 | Title::Pes2017),
            title,
            settings: crate::pes2021_settings::Pes2021Settings::new(title, store.clone()),
            store,
            identity: None,
        }
    }

    pub fn with_identity(mut self, identity: crate::account::ConnectionIdentity) -> Self {
        self.settings = self.settings.with_identity(identity.clone());
        self.identity = Some(identity);
        self
    }

    fn pid(&self, request: &KvMessage) -> Option<i64> {
        match &self.identity {
            Some(identity) => identity.pid(),
            None => request.num("pid"),
        }
    }
}

impl ContextHandler for Pes2018Features {
    fn context(&self) -> Context {
        Context::Menu
    }

    fn serves(&self, _context: Context) -> bool {
        false
    }

    fn commands(&self) -> &'static [&'static str] {
        match (self.active, self.title) {
            (true, Title::Pes2014) => PES2014_COMMANDS,
            (true, Title::Pes2017) => PES2015_COMMANDS,
            (true, _) => COMMANDS,
            _ => &[],
        }
    }

    /// Partial: the shapes are READ, the content is not hosted.
    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        (self.active
            && self.commands().contains(&command)
            && crate::pes2021_myclub::spend_refusal_of(self.title, command).is_none())
        .then_some(Fidelity::Partial)
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        if !self.active {
            return None;
        }
        let command = request.command()?;
        if !self.commands().contains(&command) {
            return None;
        }
        // A command that spends GP or coins is refused for want of funds by the
        // myClub handler behind this one, which is the right answer for a
        // player with no wallet.
        if crate::pes2021_myclub::spend_refusal_of(self.title, command).is_some() {
            return None;
        }
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        match command {
            SET_GP_ACHIEVEMENT => self.settings.answer(request),
            SET_QUICKMATCHOPTION => Some(reply),
            GET_QUICKMATCHOPTION => {
                let saved = self
                    .pid(request)
                    .and_then(|pid| self.store.get(pid, QUICKMATCH_KEY));
                for name in QUICKMATCH_FIELDS {
                    let value = saved
                        .as_ref()
                        .and_then(|f| f.iter().find(|(k, _)| k == name))
                        .map(|(_, v)| v.as_str())
                        .unwrap_or_default();
                    reply.set_text(name, value);
                }
                Some(reply)
            }
            _ => {
                let spec = spec_of(command).or_else(|| pes2015_spec(command))?;
                Some(shaped(spec, request, reply))
            }
        }
    }

    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.active || matches!(self.title, Title::Pes2014 | Title::Pes2017) {
            return None;
        }
        if request.command() == Some(SET_GP_ACHIEVEMENT) {
            return self.settings.world_side_effect(conn, request);
        }
        if request.command() != Some(SET_QUICKMATCHOPTION) {
            return None;
        }
        // The connection's own player, never the request's `pid`.
        let pid = crate::pes2021_world::player_of(conn)?;
        let fields = QUICKMATCH_FIELDS
            .iter()
            .map(|name| {
                (
                    name.to_string(),
                    player_settings::text_of(request, name).unwrap_or_default(),
                )
            })
            .collect::<Vec<_>>();
        let key = QUICKMATCH_KEY.to_string();
        self.store
            .save(pid, &key, fields.clone())
            .then_some(Command::SaveProfileData { conn, key, fields })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spec_builds_its_fields_in_their_types() {
        let mut request = KvMessage::new();
        request.set_num("block_id", 3);
        let reply = shaped(
            "r:block{e:block_id n:block_user_count} t:flag=NO l:rows n:rows_num a:ids n:x=7",
            &request,
            KvMessage::new(),
        );
        let block = reply.record("block").expect("a record");
        assert_eq!(block.num("block_id"), Some(3));
        assert_eq!(block.num("block_user_count"), Some(0));
        assert_eq!(reply.text("flag"), Some("NO"));
        assert_eq!(reply.list("rows").map(<[_]>::len), Some(0));
        assert_eq!(reply.num("rows_num"), Some(0));
        assert_eq!(reply.array("ids").map(<[_]>::len), Some(0));
        assert_eq!(reply.num("x"), Some(7));
    }

    #[test]
    fn every_command_has_one_shape() {
        let mut seen = std::collections::BTreeSet::new();
        for (command, _) in SHAPES {
            assert!(seen.insert(*command), "{command} listed twice");
        }
    }
}
