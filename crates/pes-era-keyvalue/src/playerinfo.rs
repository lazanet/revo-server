//! What the account context says about one player: `CMD_GET_PLAYERINFO` and
//! `CMD_GET_PLAYERLIST`.
//!
//! # Where the field names come from
//!
//! Observed on the wire from a recorded session that real PES 2013
//! clients connect to, recorded in `corpus/seam/captured-kv-session.json`. Both
//! commands were answered for a player right after `CMD_CREATE_PLAYER`, so the
//! capture is a brand-new player's record: every counter is zero and every
//! setting is whatever the server hands out before the player has touched it.
//! That is a stronger source than the decompile for these two commands, which
//! lists them among the replies whose parser it could not follow.
//!
//! # Two spellings of an array, both correct
//!
//! `player_data` in `CMD_GET_PLAYERLIST` is a list of records: each entry is its
//! own key-value group, written with [`pes_proto::KvMessage::set_list`].
//! `teamLog` and `desired_position` in `CMD_GET_PLAYERINFO` are not that. Each
//! index is a literal key name - `teamLog[0]`, `teamLog[1]`, and so on - five
//! entries for `teamLog` and thirteen for `desired_position`. Nothing groups
//! them into a record on the wire, so [`PlayerInfo::write_into`] formats each key
//! and calls `set_num` or `set_text` on it directly instead of building a list.
//!
//! # What is chosen rather than observed
//!
//! A recorded session spelled a brand-new player's band `"D3C"`, in `div` and
//! in the list entry's `division`. PES 2013 has no such spelling: its bands
//! are read from the client in [`crate::pes2013_division`], and its replies
//! carry those, derived from the World's rating ([`PlayerInfo::with_stats`],
//! [`PlayerSummary::with_pes2013_division`]). `"D3C"` stays the default of the
//! shared structs for the titles whose tables have not been read here.
//!
//! The match counters - matches, wins, draws, losses, streaks, goals and
//! disconnections - are the World's count of the matches the player finished
//! (`pes_world::records`), carried on the profile. A player with none reads as
//! the observed brand-new-player default of zero.

use pes_proto::KvMessage;
use pes_world::ids::wire_pid;
use pes_world::model::Profile;

/// How many `teamLog[N]` keys the recorded session carries.
const TEAM_LOG_LEN: usize = 5;
/// How many `desired_position[N]` keys the recorded session carries.
const DESIRED_POSITION_LEN: usize = 13;

/// Field names shared by `CMD_GET_PLAYERINFO` and the `CMD_GET_PLAYERLIST` entry
/// record, as observed. Both spell the player's name and points the same way.
const NAME: &str = "name";
const POINT: &str = "point";
const MATCH_NUM: &str = "match_num";
const RATING: &str = "rating";

/// Field names for `CMD_GET_PLAYERINFO`, as observed.
#[allow(dead_code)] // observed field name, kept to document the schema
const DIV: &str = "div";
const WIN_NUM: &str = "win_num";
const LOSE_NUM: &str = "lose_num";
const DRAW_NUM: &str = "draw_num";
const CONT_WIN_NUM: &str = "contWin_num";
const CONT_WIN_MAX_NUM: &str = "contWinMax_num";
const DISCONNECT_NUM: &str = "disconnect_num";
const DISCON_WIN_NUM: &str = "disconWin_num";
const DISCON_LOSE_NUM: &str = "disconLose_num";
const BIRTHMONTH: &str = "birthmonth";
const BIRTHDAY: &str = "birthday";
const COUNTRY: &str = "country";
const AREA: &str = "area";
const FAVORITE_TEAM: &str = "favoriteTeam";
const FAVORITE_PLAYER: &str = "favoritePlayer";
const INTRO: &str = "intro";
const KIND: &str = "kind";
const MANNER: &str = "manner";
const GOAL: &str = "goal";
const LOST_GOAL: &str = "lostGoal";
const RANK: &str = "rank";
#[allow(dead_code)] // observed field name, kept to document the schema
const LANG: &str = "lang";
const ENABLE_CHAT: &str = "enable_chat";
#[allow(dead_code)] // observed field name, kept to document the schema
const TOTAL_COMBINATION: &str = "total_combination";
#[allow(dead_code)] // observed field name, kept to document the schema
const MAX_COMBINATION: &str = "max_combination";
const DLCONTENT: &str = "dlcontent";
const PATCH_VERSION: &str = "patch_version";
#[allow(dead_code)] // observed field name, kept to document the schema
const SELFREPORT_LEVEL: &str = "selfreport_level";
#[allow(dead_code)] // observed field name, kept to document the schema
const AUTOMATCH_WANT: &str = "automatch_want";
#[allow(dead_code)] // observed field name, kept to document the schema
const BEGINNERMARK: &str = "beginnermark";
#[allow(dead_code)] // observed field name, kept to document the schema
const POSITION_WANT: &str = "position_want";
const LIST_NUM: &str = "list_num";
/// `compe_name` of the one `compe_list` record. CHOSEN; the parser copies up
/// to 0x60 bytes and does not compare it.
const COMPE_LIST_NAME: &str = "Online Cups";

/// Field names for `CMD_GET_PLAYERLIST`'s reply and its per-entry record.
///
/// The entry spells division out in full, unlike `CMD_GET_PLAYERINFO`'s `div` -
/// an easy transcription trap, so both spellings are named as their own
/// constants rather than one shared one.
/// Values the recorded session carries for a player who has just been created.
///
/// Named because the same four appear in the block player list as well as here,
/// with the same values, and one definition is what keeps them from drifting
/// apart. See `crate::lists::BlockPlayer`.
///
/// Observed from a recorded session, and not a spelling PES 2013 knows (see
/// [`crate::pes2013_division`]); kept for the other titles that share these
/// structs, whose own tables nothing here has read.
pub const DEFAULT_DIVISION: &str = "D3C";
pub const DEFAULT_RATING: i64 = 500;
// The World starts every rating at the value a brand-new player is shown, so
// a player's first result moves the number their card already showed.
const _: () = assert!(DEFAULT_RATING == pes_world::standings::START_RATING as i64);
pub const DEFAULT_KIND: &str = "NORMAL";
pub const DEFAULT_LANG: &str = "EN";

const PLAYER_COUNT: &str = "player_count";
const PLAYER_DATA: &str = "player_data";
const PID: &str = "pid";
const DATE: &str = "date";
const DIVISION: &str = "division";

/// `"YES"` or `"NO"`, the way this command spells its flags. Distinct from
/// [`crate::gateinfo`]'s `flag`, which spells the same idea `"1"`/`"0"` for a
/// different command.
fn yn(on: bool) -> &'static str {
    if on {
        "YES"
    } else {
        "NO"
    }
}

/// `CMD_GET_PLAYERINFO`'s reply body.
///
/// Field order here follows the order the recorded session carries them in, so the
/// struct doubles as a checklist against the capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerInfo {
    /// Not part of the observed *defaults*: it identifies whichever player the
    /// capture happened to be about, not a property of being a brand-new player.
    /// [`Default`] leaves it empty rather than echoing the capture's generated
    /// name, which would read as a real default when it is really one session's
    /// arbitrary data.
    pub name: String,
    pub division: String,
    pub matches: i64,
    pub wins: i64,
    pub losses: i64,
    pub draws: i64,
    pub win_streak: i64,
    pub win_streak_max: i64,
    pub disconnects: i64,
    pub disconnect_wins: i64,
    pub disconnect_losses: i64,
    pub birth_month: i64,
    pub birth_day: i64,
    pub country: i64,
    pub area: i64,
    pub favorite_team: i64,
    /// An identifier into the game's own player database, the way
    /// [`Profile::favourite_player`] is. Handed back opaque; never resolved.
    pub favorite_player: i64,
    pub intro: String,
    pub kind: String,
    pub rating: i64,
    pub manner: i64,
    pub points: i64,
    pub goals: i64,
    pub goals_conceded: i64,
    pub rank: i64,
    pub lang: String,
    pub chat_enabled: bool,
    /// `teamLog[0]` through `teamLog[4]`: the teams the player chose in the last
    /// five matches, newest first, the team ids `CMD_SET_GAMETEAM` carries
    /// (`home_team_id` and `away_team_id`). READ: the parser (`0x5a8970`) takes
    /// five integers into the record at +0x3cc, and the Online Record page is
    /// labelled "Teams Chosen in Last 5 Matches". INFERRED: that the slots are
    /// those ids and are ordered newest first. A player with fewer than five
    /// matches leaves the rest at zero, the value a new player was observed to
    /// have.
    pub team_log: [i64; TEAM_LOG_LEN],
    pub total_combination: i64,
    pub max_combination: i64,
    pub dlc_version: String,
    pub patch_version: String,
    pub selfreport_level: String,
    pub automatch_wanted: bool,
    pub beginner_mark: bool,
    pub position_wanted: String,
    /// `desired_position[0]` through `desired_position[12]`, one flag per pitch
    /// position. The recorded session carries `"NO"` for all thirteen for a player who
    /// has not set any.
    pub desired_positions: [bool; DESIRED_POSITION_LEN],
    pub list_num: i64,
    /// The competition record PES 2011 and 2012 read as `compe_list`. `None`
    /// for every other title, which does not read it. See
    /// [`PlayerInfo::with_competition_counts`].
    pub competitions: Option<pes_world::competition::CompetitionCounts>,

    // --- Read by the client, never sent by the captured session ---
    //
    // Sixteen names the PES 2013 binary's own `CMD_GET_PLAYERINFO` field table
    // lists and `corpus/seam/captured-kv-session.json` does not contain, which is
    // the difference between what a client reads and what one recorded session
    // happened to send. See `corpus/pes2013/reference/command-schema.txt`.
    //
    // Their types are read from the same table. Their values are a brand-new
    // player's, on exactly the reasoning this module's doc comment already gives
    // for the counters above: the domain tracks none of this yet, so every
    // counter is zero and every label is the default the observed fields use.
    /// Whether this player is online now. The recorded session has no field for it, so
    /// the spelling is this module's `yn` like every other flag here.
    pub is_login: bool,
    /// The Master League Online record, which is a second set of the same
    /// counters as above kept for a different mode.
    pub ml_wins: i64,
    pub ml_losses: i64,
    pub ml_draws: i64,
    pub ml_win_streak: i64,
    pub ml_win_streak_max: i64,
    pub ml_goals: i64,
    pub ml_goals_conceded: i64,
    pub ml_points: i64,
    /// The Master League skill level. Same table as `skill_level` (READ,
    /// [`crate::pes2013_division`]).
    pub ml_skill_level: String,
    /// The player's skill level, PES 2013's table `0x61`, from the rating.
    /// PES 2013's parser has no `div`; `division` above is for the other
    /// titles.
    pub skill_level: String,
    /// The unlockable title shown beside the name. Zero is "none chosen", the
    /// same value `crate::lists::BlockPlayer` sends.
    pub nickname_id: i64,
    /// Fair play, and how often this player drops out.
    ///
    /// **Types read from the parser, not from the schema.** The extracted
    /// schema calls both a `record`, and the client's own reply parser
    /// (`FUN_005a8970`, the one `CMD_GET_PLAYERINFO`'s state machine at
    /// `0x5a9a60` calls) disagrees: they sit in a three-field descriptor block
    /// with `fairplay_num` as type 4 and `disconnect_rate` as type 9, which are
    /// int32 and text. `manner` is the third, type 9, and already went out.
    ///
    /// That block is entered only when `manner` is present, which it always is
    /// here, so the client reaches for these two every time and found neither.
    ///
    /// `fairplay_num` is zero: nothing here counts fair play.
    ///
    /// Both were OBSERVED broken on a retail client (2026-09-30): the profile
    /// page's "Number of Disconnections" read "No String" for `"0"`.
    /// `disconnect_rate` and the `manner` inside the same record each go
    /// through the enum lookup `FUN_010f97b0(table, text)` (`0x1c` and
    /// `0x2f`), which misses on anything outside its table. Both tables are
    /// static and READ ([`crate::pes2013_division`]), so this sends their
    /// entries: `disconnect_rate` from the share of matches finished, and
    /// `manner` as its index into `C`..`AAA`.
    pub fairplay_num: i64,
    pub disconnect_rate: String,
    /// The team this player registered, and what it is called.
    ///
    /// Flat fields of this generation's reply, and **not** the PES 2017 nested
    /// `regist_team_info` record that `team_record` builds - which is why they
    /// went missing here for as long as they did: the names appear in this file,
    /// in the other generation's writer, so a search for them found them and a
    /// PES 2013 client never received them.
    ///
    /// Zero and empty is a player who has chosen no team, which is what a
    /// brand-new profile is. Nothing here assigns one yet.
    pub base_team_id: i64,
    pub team_name: String,
    /// The strength and budget of the player's chosen team.
    pub team_power: i64,
    pub team_resource: i64,
    /// Matches across every mode, where `match_num` above counts one of them.
    pub total_match_num: i64,
    /// The console-account id this era carries for its Xbox build. Zero on PC,
    /// which is the only platform this server is reached from.
    pub xuid: i64,
}

impl Default for PlayerInfo {
    /// The values the recorded session carries for a brand-new player, field for field,
    /// except `name` - see its doc comment.
    fn default() -> Self {
        Self {
            name: String::new(),
            division: DEFAULT_DIVISION.to_string(),
            matches: 0,
            wins: 0,
            losses: 0,
            draws: 0,
            win_streak: 0,
            win_streak_max: 0,
            disconnects: 0,
            disconnect_wins: 0,
            disconnect_losses: 0,
            birth_month: 0,
            birth_day: 0,
            country: 0,
            area: 0,
            favorite_team: 0,
            favorite_player: 0,
            intro: String::new(),
            kind: DEFAULT_KIND.to_string(),
            rating: DEFAULT_RATING,
            manner: 3,
            points: 0,
            goals: 0,
            goals_conceded: 0,
            rank: 0,
            lang: DEFAULT_LANG.to_string(),
            chat_enabled: true,
            team_log: [0; TEAM_LOG_LEN],
            total_combination: 0,
            max_combination: 0,
            dlc_version: "1.00".to_string(),
            patch_version: "1.00".to_string(),
            selfreport_level: "PRO".to_string(),
            automatch_wanted: true,
            beginner_mark: true,
            position_wanted: "CF".to_string(),
            desired_positions: [false; DESIRED_POSITION_LEN],
            list_num: 0,
            competitions: None,
            is_login: true,
            ml_wins: 0,
            ml_losses: 0,
            ml_draws: 0,
            ml_win_streak: 0,
            ml_win_streak_max: 0,
            ml_goals: 0,
            ml_goals_conceded: 0,
            ml_points: 0,
            ml_skill_level: crate::pes2013_division::DEFAULT_SKILL_LEVEL.to_string(),
            skill_level: crate::pes2013_division::DEFAULT_SKILL_LEVEL.to_string(),
            nickname_id: 0,
            fairplay_num: 0,
            disconnect_rate: crate::pes2013_division::DISCONNECT_RATES[0].to_string(),
            base_team_id: 0,
            team_name: String::new(),
            team_power: 0,
            team_resource: 0,
            total_match_num: 0,
            xuid: 0,
        }
    }
}

impl PlayerInfo {
    /// Builds a reply body from what the domain's [`Profile`] knows.
    ///
    /// `name`, `points`, `favorite_player` and the match counters come from
    /// the profile. `division` stays at the confirmed default rather than being
    /// derived from `Profile::division()`, for the reason given in this
    /// module's doc comment. Everything else is a setting nothing here has any
    /// opinion about, so it stays at the brand-new-player default.
    ///
    /// `rank` comes from `Profile::rank`, which `World::on_get_profile_detail`
    /// fills with this era's own league placement
    /// (`pes_world::records::Records::rank_of`) before the message reaches
    /// here. Left at the unset default of zero, this is what a real client was
    /// observed showing its Rank and Rating fields as "-" for (2026-09-30):
    /// `rank` never reached this reply before this fix, so every played
    /// profile read as rank zero, indistinguishable from an unranked one.
    pub fn from_profile(profile: &Profile) -> Self {
        Self {
            name: profile.name.as_str().to_string(),
            points: i64::from(profile.points),
            favorite_player: i64::from(profile.favourite_player),
            rank: i64::from(profile.rank),
            team_log: team_log_of(&profile.recent_teams),
            ..Self::default()
        }
        .with_stats(&profile.stats)
    }

    /// The counters of a player's match record, from what the World counted
    /// (`pes_world::records`).
    ///
    /// Which counter goes where is read from the field names: `match_num`
    /// matches, `contWin_num` and `contWinMax_num` the current and longest
    /// run of wins, `goal` and `lostGoal` goals scored and conceded,
    /// `disconnect_num` matches walked out of, `disconWin_num` wins because
    /// the opponent walked out and `disconLose_num` losses because this player
    /// did (INFERRED; the client's parser gives names and types, not meaning).
    /// `total_match_num` counts every mode, and this server has one.
    ///
    /// `rating` is the World's (`pes_world::standings`), which reads as the
    /// observed brand-new value of [`DEFAULT_RATING`] until the player's first
    /// rated match. `skill_level` and `disconnect_rate` follow from it and
    /// from the finish rate ([`crate::pes2013_division`], thresholds CHOSEN).
    pub fn with_stats(mut self, s: &pes_world::records::PlayerStats) -> Self {
        let n = i64::from;
        self.rating = n(s.current_rating());
        self.skill_level = crate::pes2013_division::skill_level(s.current_rating()).to_string();
        self.disconnect_rate =
            crate::pes2013_division::disconnect_rate(s.finish_rate()).to_string();
        self.matches = n(s.played);
        self.wins = n(s.won);
        self.losses = n(s.lost);
        self.draws = n(s.drawn);
        self.win_streak = n(s.win_streak);
        self.win_streak_max = n(s.best_win_streak);
        self.disconnects = n(s.disconnects);
        self.disconnect_wins = n(s.disconnect_wins);
        self.disconnect_losses = n(s.disconnect_losses);
        self.goals = n(s.goals_for);
        self.goals_conceded = n(s.goals_against);
        self.total_match_num = n(s.played);
        self
    }

    /// The Master League Online club the player keeps
    /// (`crate::pes2013_ml`), for the record's Master League page.
    ///
    /// READ, the parser `0x5a8970`: `team_name` (+0x420), `base_team_id`
    /// (+0x4b2, 16 bits), `team_power`, `team_resource` and the `ml_*`
    /// counters are read as one block (+0x420 to +0x4dc), between `manner` and
    /// `list_num`, so the team they name is the Master League club and not the
    /// player's Ranking Match team. That the page shows "-" for a player whose
    /// reply names no club is OBSERVED (2026-10-06); which of these fields the
    /// page tests is INFERRED. Its Rating row shows "-" until the club has
    /// played five matches (READ, `0x6ba51c`: wins, draws and losses summed
    /// against 5), whatever `ml_point` holds.
    pub fn with_ml_club(mut self, club: &crate::pes2013_ml::Club) -> Self {
        let r = &club.record;
        self.team_name = club.name.clone();
        self.base_team_id = club.base_team_id;
        self.team_power = club.team_power();
        // The page's "Total Assets" row (OBSERVED, it read 0 for 0). That the
        // club's funds are what Konami put there is INFERRED from the label.
        self.team_resource = club.funds;
        self.ml_points = r.point;
        self.ml_wins = r.win;
        self.ml_draws = r.draw;
        self.ml_losses = r.lose;
        self.ml_win_streak = r.streak;
        self.ml_win_streak_max = r.best_streak;
        self.ml_goals = r.goals_for;
        self.ml_goals_conceded = r.goals_against;
        self.ml_skill_level = crate::pes2013_division::ml_skill_level(r.point).to_string();
        self
    }

    /// The player's competition counts, as the `compe_list` PES 2011 and PES
    /// 2012 read after `list_num`.
    ///
    /// READ, PES 2012 `0x602750` (and the same keys in PES 2011's image): the
    /// parser takes `list_num` records of `compe_name`, `compe_kind` (an
    /// enumeration lookup, so the name must be one of the client's),
    /// `cup_file_name`, `mode` (`NORMAL` or `ML`), `prize_num`, `playoff_num`
    /// and `join_num`, each key optional and each stored in a 152-byte slot.
    /// Which screen field each count fills is INFERRED from the names and from
    /// the three counters of the Competition page ("Competitions Entered",
    /// "Won", "Knockout phase Appearances"): `join_num`, `prize_num`,
    /// `playoff_num`. CHOSEN: one record, under the kind this server's cups
    /// are listed under, since the page's choice among several records was not
    /// read. `cup_file_name` is left out: nothing here has a cup file.
    pub fn with_competition_counts(
        mut self,
        counts: pes_world::competition::CompetitionCounts,
    ) -> Self {
        self.competitions = Some(counts);
        self
    }

    /// `CMD_GET_PLAYERINFO`.
    /// **Only the fields PES 2013 reads.**
    ///
    /// Twenty-eight more used to go out - `name`, `div`, `point`, `goal`,
    /// `rank`, `lang`, `xuid`, `desired_position[0..12]` and the rest - and
    /// none of them appear in `FUN_005a8970`, the consumer the client's request
    /// template hands this reply to. They appeared in a recorded session, which
    /// does not show what the client reads.
    ///
    /// The client did not accept them either, for a reason that has
    /// nothing to do with their names: they made the frame **1240 bytes**. This
    /// family frames in at most 1024 and splits anything longer across
    /// `0x0070`/`0x0071`/`0x0072`, which is how the client sends its own 24 KB
    /// avatar. `CMD_GET_PLAYERINFO` was the only reply this server ever sent
    /// over 1024, and the client closed the connection on receiving it, every
    /// session, which it reports as "Unable to connect.". Without them the
    /// payload is 704 bytes.
    ///
    /// Sending it split is the general fix and this era's encoder cannot do it
    /// yet; see `crate::envelope`, which already decodes the three ids.
    pub fn write_into(&self, reply: &mut KvMessage) {
        reply.set_num(MATCH_NUM, self.matches);
        reply.set_num(WIN_NUM, self.wins);
        reply.set_num(LOSE_NUM, self.losses);
        reply.set_num(DRAW_NUM, self.draws);
        reply.set_num(CONT_WIN_NUM, self.win_streak);
        reply.set_num(CONT_WIN_MAX_NUM, self.win_streak_max);
        reply.set_num(DISCONNECT_NUM, self.disconnects);
        reply.set_num(DISCON_WIN_NUM, self.disconnect_wins);
        reply.set_num(DISCON_LOSE_NUM, self.disconnect_losses);
        reply.set_num(BIRTHMONTH, self.birth_month);
        reply.set_num(BIRTHDAY, self.birth_day);
        // Text, not numbers. The client fetches these four through a string
        // reader in `CMD_GET_PLAYERINFO`, which the extracted vocabulary
        // records field by field. The same names are numbers in the quick match
        // member record, so the type belongs to the command and not to the
        // name - which is why reading it off another message is not enough.
        reply.set_text(COUNTRY, &self.country.to_string());
        // The client reads both as text and prints them as they come, so a
        // player who chose none showed a literal "0" on the profile page
        // (OBSERVED 2026-10-22). Empty text is the unset value; a chosen id
        // still goes out as the number it is.
        for (key, value) in [
            (FAVORITE_TEAM, self.favorite_team),
            (FAVORITE_PLAYER, self.favorite_player),
        ] {
            if value == 0 {
                reply.set_text(key, "");
            } else {
                reply.set_num(key, value);
            }
        }
        reply.set_text(INTRO, &self.intro);
        reply.set_num(RATING, self.rating);
        // Six the consumer asks for that the static extractor never saw, found
        // by running FUN_005a8970 under emulation on this reply. Types are the
        // getters it calls: xuid through the 64-bit one, area, goal and rank
        // through the number one, name and kind through the string one.
        reply.set_num("xuid", self.xuid);
        reply.set_text(NAME, &self.name);
        reply.set_num(AREA, self.area);
        reply.set_text(KIND, &self.kind);
        reply.set_num(GOAL, self.goals);
        reply.set_num(RANK, self.rank);
        // A record, not a scalar. The consumer reads `manner` as text and then
        // parses that text as a record of its own, reading `fairplay_num`,
        // `manner` and `disconnect_rate` out of it. Run under emulation
        // (tools/pes13/emu), only `manner={...}` delivers all three: a flat
        // `manner="3"` loses them, and a quoted record loses `disconnect_rate`.
        let mut manner = KvMessage::new();
        manner.set_num("fairplay_num", self.fairplay_num);
        manner.set_text(MANNER, crate::pes2013_division::manner(self.manner));
        manner.set_text("disconnect_rate", &self.disconnect_rate);
        reply.set_record(MANNER, manner);
        reply.set_num(LOST_GOAL, self.goals_conceded);
        reply.set_text(ENABLE_CHAT, yn(self.chat_enabled));
        // A list on the wire, never `name[i]=`. The client's record builder
        // (`FUN_00ce4610`) requires `=` after every key and gives up on the
        // whole message otherwise, so one `name[0]=` token loses every field,
        // `rqid` included, and the request it answers times out. The bracketed
        // spelling in the client's image is the *path* its getters build to
        // index into a list (`FUN_00ce5e20` concatenating `[` and `]`), not a
        // key it expects to find.
        reply.set_num_array("teamLog", &self.team_log);
        reply.set_text(DLCONTENT, &self.dlc_version);
        reply.set_text(PATCH_VERSION, &self.patch_version);
        match self.competitions {
            Some(c) => {
                reply.set_num(LIST_NUM, 1);
                let mut entry = KvMessage::new();
                entry.set_text("compe_name", COMPE_LIST_NAME);
                entry.set_text("compe_kind", crate::pes2013_compe::KIND);
                entry.set_text("mode", "NORMAL");
                entry.set_num("prize_num", i64::from(c.won));
                entry.set_num("playoff_num", i64::from(c.knockout));
                entry.set_num("join_num", i64::from(c.entered));
                reply.set_list("compe_list", vec![entry]);
            }
            None => {
                reply.set_num(LIST_NUM, self.list_num);
            }
        }
        // The sixteen the capture never carried. See the struct's own note.
        reply.set_text("is_login", yn(self.is_login));
        reply.set_num("ml_win_num", self.ml_wins);
        reply.set_num("ml_lose_num", self.ml_losses);
        reply.set_num("ml_draw_num", self.ml_draws);
        reply.set_num("ml_contWin_num", self.ml_win_streak);
        reply.set_num("ml_contWinMax_num", self.ml_win_streak_max);
        reply.set_num("ml_goal", self.ml_goals);
        reply.set_num("ml_lostGoal", self.ml_goals_conceded);
        reply.set_num("ml_point", self.ml_points);
        reply.set_text("ml_skill_level", &self.ml_skill_level);
        reply.set_text("skill_level", &self.skill_level);
        reply.set_num("nickname_id", self.nickname_id);
        reply.set_num("base_team_id", self.base_team_id);
        reply.set_text("team_name", &self.team_name);
        reply.set_num("team_power", self.team_power);
        reply.set_num("team_resource", self.team_resource);
        reply.set_num("total_match_num", self.total_match_num);
    }
}

/// `CMD_GET_PLAYERINFO`, for PES 2017.
///
/// **A different reply from the 2010-2013 one**, not a subset of it. That
/// generation's shape is flat, with `div`, `point`, `automatch_want` and
/// indexed keys like `desired_position[0]`; PES 2017 reads none of them and
/// faults inside msgpack at `0x04370862` when it is sent them. Its own
/// vocabulary, at `0x223a4e0`, is a handful of scalars and five nested records:
/// `rankmatch_stats`, `rankmatch_teamLog`, `regist_team_info`, `myclub_stats`
/// and `myclub_coach_stats`, where the three `*_stats` share the same ten
/// fields.
///
/// Only the fields whose name and type the vocabulary settles are written. The
/// rest are left out on purpose, because a key that is absent leaves the
/// client's field at its default while a key in the wrong shape crashes it, and
/// `xuid`, `xuid_one` and `rankmatch_teamLog` are not established here. Filling
/// them in wants a capture of a recorded session, which no longer exists, or a read
/// of the code that consumes each one.
pub fn write_player_info_2017(reply: &mut KvMessage, info: &PlayerInfo) {
    reply.set_text("name", &info.name);
    // `manner` is **not** a number here, whatever it is in the older
    // generations. The decoder compares the key at `0x408340a` and then unpacks
    // that value's own bytes as a nested document. Sent the integer 3, the
    // client reads the halves of its 64-bit value as a length and a pointer:
    // three bytes at address zero. That is the page fault at `0x04370862`,
    // `mov al,[edi]`, msgpack reading its first type byte.
    //
    // Left out rather than guessed at. An empty record would not do either,
    // because a zero-length value has a null pointer too and faults the same
    // way. What the record contains is not established; the vocabulary puts
    // `disconnect_rate` next to it, which may well be inside it.
    reply.set_num("favoriteTeam", info.favorite_team);
    reply.set_num("favoritePlayer", info.favorite_player);
    reply.set_text("intro", &info.intro);
    reply.set_num("disconnect_rate", 0);

    reply.set_record("rankmatch_stats", stats_record(info));
    // The match counters are the quick matches this server plays; myClub is
    // another mode, and nobody has played it here.
    let no_matches = PlayerInfo {
        division: info.division.clone(),
        rating: info.rating,
        ..PlayerInfo::default()
    };
    reply.set_record("myclub_stats", stats_record(&no_matches));
    reply.set_record("myclub_coach_stats", stats_record(&no_matches));
    reply.set_record("regist_team_info", team_record(info));
}

/// The ten fields the three `*_stats` records share.
fn stats_record(info: &PlayerInfo) -> KvMessage {
    let mut r = KvMessage::new();
    r.set_text("division", &info.division)
        .set_num("rating", info.rating)
        .set_num("match_num", info.matches)
        .set_num("win_num", info.wins)
        .set_num("lose_num", info.losses)
        .set_num("draw_num", info.draws)
        .set_num("contWin_num", info.win_streak)
        .set_num("contWinMax_num", info.win_streak_max)
        .set_num("goal", info.goals)
        .set_num("lostGoal", info.goals_conceded);
    r
}

/// The five `teamLog` slots from the profile's recent teams, newest first.
fn team_log_of(recent: &[u16]) -> [i64; TEAM_LOG_LEN] {
    let mut log = [0; TEAM_LOG_LEN];
    for (slot, team) in log.iter_mut().zip(recent) {
        *slot = i64::from(*team);
    }
    log
}

/// `regist_team_info`: the club this player registered.
///
/// Every value is a placeholder for a player who has not chosen a team, which
/// is what a brand-new profile is. Nothing here is observed.
fn team_record(info: &PlayerInfo) -> KvMessage {
    let mut r = KvMessage::new();
    // `hometown` is left out for the same reason as `manner`: the decoder
    // unpacks it as a nested document (`0x408442e`), so neither a string nor an
    // empty value is safe.
    r.set_num("base_team_id", 0)
        .set_text("team_name", "")
        .set_num("nation_id", 0)
        .set_num("label", 0)
        .set_text("name", &info.name)
        .set_num("active_squad_power", 0)
        .set_num("active_squad_level", 0)
        .set_num("cloud_squad_power", 0)
        .set_num("cloud_squad_level", 0);
    r
}

/// One entry of `CMD_GET_PLAYERLIST`'s `player_data`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerSummary {
    /// The profile this entry is about. Unlike [`PlayerInfo::name`], this has to
    /// identify a real player to be useful at all, so [`Default`] uses
    /// [`pes_world::ids::ProfileId`]'s own zero-is-absent convention rather than
    /// leaving it as a value that looks like a real id.
    pub pid: i64,
    /// Unix seconds, observed as `0` for a brand-new player. What event it marks
    /// is not established.
    pub date: i64,
    pub points: i64,
    pub name: String,
    pub matches: i64,
    pub division: String,
    pub rating: i64,
}

impl Default for PlayerSummary {
    /// The values the recorded session carries for a brand-new player, field for field,
    /// except `pid` and `name` - see their doc comments.
    fn default() -> Self {
        Self {
            pid: 0,
            date: 0,
            points: 0,
            name: String::new(),
            matches: 0,
            division: DEFAULT_DIVISION.to_string(),
            rating: DEFAULT_RATING,
        }
    }
}

impl PlayerSummary {
    /// Builds one `player_data` entry from what the domain's [`Profile`] knows.
    ///
    /// `division` stays at the shared default; PES 2013 replaces it with
    /// [`Self::with_pes2013_division`].
    pub fn from_profile(profile: &Profile) -> Self {
        Self {
            pid: wire_pid(profile.id.get()),
            name: profile.name.as_str().to_string(),
            points: i64::from(profile.points.max(profile.stats.points())),
            matches: i64::from(profile.stats.played),
            rating: i64::from(profile.stats.current_rating()),
            ..Self::default()
        }
    }

    /// `division` in PES 2013's spelling, from the entry's rating: its parser
    /// (`0x553790`) looks the text up in table `0x1d`, `D5` to `D1`
    /// ([`crate::pes2013_division`]).
    pub fn with_pes2013_division(mut self) -> Self {
        self.division = crate::pes2013_division::division_of(self.rating).to_string();
        self
    }

    fn record(&self) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_num(PID, self.pid);
        r.set_num(DATE, self.date);
        r.set_num(POINT, self.points);
        r.set_text(NAME, &self.name);
        r.set_num(MATCH_NUM, self.matches);
        r.set_text(DIVISION, &self.division);
        r.set_num(RATING, self.rating);
        r
    }
}

/// `CMD_GET_PLAYERLIST`.
///
/// The count is written even when the list is empty, the same reasoning as
/// [`crate::gateinfo::GateInfo::write_information`]: a client that reads a count
/// before looping wants to read zero, not to find the field missing.
pub fn write_player_list(reply: &mut KvMessage, players: &[PlayerSummary]) {
    reply.set_num(PLAYER_COUNT, players.len() as i64);
    reply.set_list(
        PLAYER_DATA,
        players.iter().map(PlayerSummary::record).collect(),
    );
}

/// `CMD_GET_PLAYERLIST`, for a client that reads `player_data` as one record.
///
/// **Observed on a retail PES 2017.** Its generated decoder takes the
/// `player_data` value's own bytes, unpacks them, and walks the result with a
/// 32-byte stride, which is `msgpack_object_kv` - a map, not an array. Handed
/// the array of records the recorded PES 2021 session carries, it unpacks the element
/// pointer as though it were the document, gets a null back, and faults reading
/// through it at `0x04050c60`, the first instruction of that loop.
///
/// One record is all the command can carry for this title, which its own first
/// run screen agrees with: "Once created, User Data cannot be deleted or
/// recreated." Extra profiles are dropped rather than sent in a shape that
/// crashes, and the count still says how many there are.
pub fn write_player_record(reply: &mut KvMessage, players: &[PlayerSummary]) {
    reply.set_num(PLAYER_COUNT, players.len() as i64);
    if let Some(first) = players.first() {
        reply.set_record(PLAYER_DATA, first.record());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_world::ids::{ProfileId, UserId};
    use pes_world::model::Name;

    #[test]
    fn a_kept_master_league_club_fills_the_club_block() {
        let mut club = crate::pes2013_ml::Club {
            name: "Player FC".into(),
            base_team_id: 2240,
            squad: crate::pes2013_ml::roster(2240),
            ..Default::default()
        };
        club.record = crate::pes2013_ml::Record {
            point: 7,
            win: 2,
            draw: 1,
            lose: 3,
            goals_for: 9,
            goals_against: 8,
            streak: 1,
            best_streak: 2,
        };
        let mut reply = KvMessage::new();
        PlayerInfo::default()
            .with_ml_club(&club)
            .write_into(&mut reply);
        assert_eq!(reply.text("team_name"), Some("Player FC"));
        assert_eq!(reply.num("base_team_id"), Some(2240));
        assert_eq!(reply.num("team_power"), Some(club.team_power()));
        assert_eq!(reply.num("team_resource"), Some(club.funds));
        assert_eq!(
            [
                "ml_point",
                "ml_win_num",
                "ml_draw_num",
                "ml_lose_num",
                "ml_goal",
                "ml_lostGoal",
                "ml_contWin_num",
                "ml_contWinMax_num"
            ]
            .map(|k| reply.num(k)),
            [7, 2, 1, 3, 9, 8, 1, 2].map(Some)
        );
        assert_eq!(
            reply.text("ml_skill_level"),
            Some(crate::pes2013_division::ml_skill_level(7))
        );
    }

    /// Every scalar and text field `CMD_GET_PLAYERINFO` carries, by wire name,
    /// in the order the recorded session carries them. The two indexed families are
    /// checked separately, since they are not single keys.
    /// In `SCALAR_FIELDS` but absent from the client's consumer, so no longer
    /// sent. Kept named rather than deleted from the list, because the list is
    /// what a recorded session was observed sending and that is still a fact.
    /// Sent by the recorded session and never asked for by `FUN_005a8970`, which was
    /// run under emulation on this reply (tools/pes13/emu). `name`, `area`,
    /// `kind`, `goal`, `rank` and `xuid` were on this list on the strength of
    /// the static extractor alone, which misses names that reach a getter
    /// through a register; the emulated consumer asks for every one of them.
    const UNREAD_BY_THE_CLIENT: &[&str] = &[
        "div",
        "point",
        "lang",
        "total_combination",
        "max_combination",
        "selfreport_level",
        "automatch_want",
        "beginnermark",
        "position_want",
    ];

    const SCALAR_FIELDS: &[&str] = &[
        NAME,
        DIV,
        MATCH_NUM,
        WIN_NUM,
        LOSE_NUM,
        DRAW_NUM,
        CONT_WIN_NUM,
        CONT_WIN_MAX_NUM,
        DISCONNECT_NUM,
        DISCON_WIN_NUM,
        DISCON_LOSE_NUM,
        BIRTHMONTH,
        BIRTHDAY,
        COUNTRY,
        AREA,
        FAVORITE_TEAM,
        FAVORITE_PLAYER,
        INTRO,
        KIND,
        RATING,
        MANNER,
        POINT,
        GOAL,
        LOST_GOAL,
        RANK,
        LANG,
        ENABLE_CHAT,
        TOTAL_COMBINATION,
        MAX_COMBINATION,
        DLCONTENT,
        PATCH_VERSION,
        SELFREPORT_LEVEL,
        AUTOMATCH_WANT,
        BEGINNERMARK,
        POSITION_WANT,
        LIST_NUM,
    ];

    fn test_profile() -> Profile {
        let mut p = Profile::new(ProfileId(3), UserId(1), Name::new("P3z3tc"));
        p.points = 250;
        p.favourite_player = 42;
        p
    }

    /// Every scalar the client's own consumer reads, and nothing beyond it.
    ///
    /// The twenty-eight that used to go out came from a recorded session and
    /// are absent from `FUN_005a8970`. They also made the frame too long to
    /// send; see `PlayerInfo::write_into`.
    #[test]
    fn every_field_the_client_reads_is_present() {
        let mut reply = KvMessage::new();
        PlayerInfo::default().write_into(&mut reply);
        for field in SCALAR_FIELDS {
            if UNREAD_BY_THE_CLIENT.contains(field) {
                assert!(
                    reply.get(field).is_none(),
                    "{field} is not read and must not be sent"
                );
                continue;
            }
            assert!(reply.get(field).is_some(), "missing {field}");
        }
    }

    /// The reply has to fit one frame.
    ///
    /// This family frames in at most 1024 bytes and splits anything longer
    /// across `0x0070`/`0x0071`/`0x0072`. This reply is the only one this
    /// server ever sent over that, and a retail client closed the connection on
    /// receiving it every time. Nothing here can split an outbound message yet,
    /// so the guard is on the size.
    #[test]
    fn the_reply_fits_in_one_frame() {
        let mut reply = KvMessage::new();
        PlayerInfo::default().write_into(&mut reply);
        let len = reply.to_payload().len();
        assert!(
            len <= 900,
            "the player record is {len} bytes and the frame limit is 1024"
        );
    }

    #[test]
    fn team_log_carries_the_recent_teams_newest_first() {
        let mut profile = Profile::new(
            pes_world::ids::ProfileId(1),
            pes_world::ids::UserId(1),
            pes_world::model::Name::new("x"),
        );
        profile.recent_teams = vec![174, 12, 9];
        let mut reply = KvMessage::new();
        PlayerInfo::from_profile(&profile).write_into(&mut reply);
        assert!(reply.to_payload().contains("teamLog=[174,12,9,0,0]"));
    }

    #[test]
    fn team_log_is_a_list_and_never_an_indexed_key() {
        let mut reply = KvMessage::new();
        PlayerInfo::default().write_into(&mut reply);
        assert_eq!(reply.array("teamLog").map(|a| a.len()), Some(TEAM_LOG_LEN));
        assert!(reply.get("teamLog[0]").is_none());
        assert!(reply.to_payload().contains("teamLog=[0,0,0,0,0]"));
        // `desired_position[..]` is not sent: keys the consumer never reads.
        assert!(reply.get("desired_position[0]").is_none());
    }

    #[test]
    fn an_empty_player_list_still_writes_a_zero_count_and_an_empty_array() {
        let mut reply = KvMessage::new();
        write_player_list(&mut reply, &[]);
        assert_eq!(reply.num(PLAYER_COUNT), Some(0));
        assert_eq!(reply.list(PLAYER_DATA), Some(&[][..]));
    }

    #[test]
    fn one_player_list_entry_carries_the_observed_record_fields() {
        let summary = PlayerSummary::from_profile(&test_profile());
        let mut reply = KvMessage::new();
        write_player_list(&mut reply, std::slice::from_ref(&summary));
        assert_eq!(reply.num(PLAYER_COUNT), Some(1));
        let entries = reply.list(PLAYER_DATA).expect("a list");
        assert_eq!(entries.len(), 1);
        for field in [PID, DATE, POINT, NAME, MATCH_NUM, DIVISION, RATING] {
            assert!(entries[0].get(field).is_some(), "missing {field}");
        }
    }

    #[test]
    fn from_profile_carries_the_domain_s_name_and_points_through() {
        let profile = test_profile();
        let info = PlayerInfo::from_profile(&profile);
        assert_eq!(info.name, "P3z3tc");
        assert_eq!(info.points, 250);
        assert_eq!(info.favorite_player, 42);

        let summary = PlayerSummary::from_profile(&profile);
        assert_eq!(summary.name, "P3z3tc");
        assert_eq!(summary.points, 250);
        assert_eq!(summary.pid, 3);
    }

    /// The gap this module documents rather than papers over: nothing in the
    /// domain feeds these, so a profile with match history still reports zero.
    #[test]
    fn from_profile_does_not_invent_match_history_or_a_division_band() {
        let info = PlayerInfo::from_profile(&test_profile());
        assert_eq!(info.wins, 0);
        assert_eq!(info.losses, 0);
        assert_eq!(info.draws, 0);
        assert_eq!(info.division, "D3C");
    }

    /// PES 2013's bands follow the rating, in the client's own spellings, and
    /// the `manner` record carries table entries rather than numbers.
    #[test]
    fn pes2013_bands_follow_the_rating() {
        let mut profile = test_profile();
        let fresh = PlayerInfo::from_profile(&profile);
        assert_eq!(fresh.skill_level, "BEGINNER");
        assert_eq!(
            PlayerSummary::from_profile(&profile)
                .with_pes2013_division()
                .division,
            "D5"
        );

        profile.stats.rating = 655;
        profile.stats.played = 10;
        profile.stats.disconnects = 1;
        let info = PlayerInfo::from_profile(&profile);
        assert_eq!(info.skill_level, "PROFESSIONAL");
        assert_eq!(info.disconnect_rate, "MID_RATE");
        assert_eq!(
            PlayerSummary::from_profile(&profile)
                .with_pes2013_division()
                .division,
            "D3"
        );

        let mut reply = KvMessage::new();
        info.write_into(&mut reply);
        let reply = KvMessage::parse_payload(&reply.to_payload());
        assert_eq!(reply.text("skill_level"), Some("PROFESSIONAL"));
        let manner = reply.record("manner").expect("manner record");
        assert_eq!(manner.text("manner"), Some("AA"));
        assert_eq!(manner.text("disconnect_rate"), Some("MID_RATE"));
    }

    /// A player with no matches shows the lowest band, and the bands follow
    /// the share of matches walked out of. The thresholds are CHOSEN.
    #[test]
    fn disconnect_rate_is_lowest_for_zero_matches_and_follows_the_ratio() {
        let band = |played: u32, disconnects: u32| {
            let mut profile = test_profile();
            profile.stats.played = played;
            profile.stats.disconnects = disconnects;
            PlayerInfo::from_profile(&profile).disconnect_rate
        };
        assert_eq!(band(0, 0), "LOW_RATE");
        assert_eq!(band(20, 1), "LOW_RATE");
        assert_eq!(band(10, 1), "MID_RATE");
        assert_eq!(band(10, 2), "SEMI_HIGH_RATE");
        assert_eq!(band(10, 3), "HIGH_RATE");
        assert_eq!(band(1, 1), "HIGH_RATE");
    }

    /// Favourites nobody chose go out as empty text, not a printed zero.
    #[test]
    fn unset_favourites_are_empty_text() {
        let mut reply = KvMessage::new();
        PlayerInfo::default().write_into(&mut reply);
        let reply = KvMessage::parse_payload(&reply.to_payload());
        assert_eq!(reply.text("favoriteTeam"), Some(""));
        assert_eq!(reply.text("favoritePlayer"), Some(""));

        let chosen = PlayerInfo {
            favorite_team: 101,
            ..PlayerInfo::default()
        };
        let mut reply = KvMessage::new();
        chosen.write_into(&mut reply);
        let reply = KvMessage::parse_payload(&reply.to_payload());
        assert_eq!(reply.num("favoriteTeam"), Some(101));
    }
}
