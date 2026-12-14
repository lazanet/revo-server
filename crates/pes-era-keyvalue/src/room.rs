//! Rooms, match settings, and the enums the client compares against.
//!
//! # The finding that matters most here
//!
//! **Match traffic in this generation is direct peer to peer.** The server's
//! entire role in getting two players connected is introducing two IP and port
//! pairs: `CMD_JOIN_ROOM` returns the owner's addresses, `CMD_GET_IPANDPORT`
//! returns them again for a named player, and the client then runs its own UDP
//! hole punch with a forty-second timeout. The decompile traced that state
//! machine end to end and says so directly.
//!
//! That is the assumption this project's whole performance model rests on, now
//! confirmed for a second generation. A server that only introduces peers does
//! not carry match traffic, so its cost per concurrent match is a row in a table
//! rather than a stream to relay. The PES 2013 capture already showed a STUN
//! endpoint surviving into this era; this is the other half of the same fact.
//!
//! # Why these enums are transcribed rather than inferred
//!
//! Every value below was read out of the client's own enum-string tables by the
//! published reverse engineering, not guessed from field names. The client
//! compares these as strings, so a wrong spelling is a silently ignored setting
//! rather than an error, which is exactly the failure that is worth spending a
//! table to avoid.
//!
//! # What is here and what is not
//!
//! Here: the wire vocabulary. Enums, `game_env`, the room and match state
//! machines, and the reply layouts whose fields the decompile resolved.
//!
//! Not here: room state. Allocating a room id, remembering who owns it and
//! knowing a player's addresses are the `World`'s job, and this era should use
//! the same `World` the fixed-binary era does rather than grow a second one.
//! [`RoomHandler`] answers what can be answered without it and refuses the three
//! commands that cannot, rather than inventing a room id with no room behind it.
//! A client that joins a room that does not exist goes on to hole-punch at an
//! address nobody is listening on, which is a worse failure than a refusal.

use pes_proto::KvMessage;

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::service::{ContextHandler, ContextService, Fidelity};

/// A wire enum: a closed set of strings the client compares against.
///
/// One macro because there are nine of them and the interesting property is the
/// same for each - that the spelling is exact, and that an unknown value is
/// rejected rather than guessed at.
macro_rules! wire_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name { $($variant),+ }

        impl $name {
            /// Every value, in the order the client's own table lists them.
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }

            pub fn parse(text: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.as_str() == text)
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

wire_enum! {
    /// Difficulty of computer-controlled players.
    CpuLevel {
        VeryEasy => "VERYEASY",
        Easy => "EASY",
        Normal => "NORMAL",
        Hard => "HARD",
        VeryHard => "VERYHARD",
        Hardest => "HARDEST",
    }
}

wire_enum! {
    /// Match length. `NOSET` is the room's default rather than zero minutes.
    GameTime {
        NoSet => "NOSET",
        FiveMinutes => "5MINUTES",
        TenMinutes => "10MINUTES",
        FifteenMinutes => "15MINUTES",
        TwentyMinutes => "20MINUTES",
        TwentyFiveMinutes => "25MINUTES",
        ThirtyMinutes => "30MINUTES",
    }
}

wire_enum! {
    /// The client's boolean. Spelled out, because it is compared as a string.
    YesNo {
        No => "NO",
        Yes => "YES",
    }
}

wire_enum! {
    /// Whether player condition is fixed or rolled.
    Condition {
        Normal => "NORMAL",
        Random => "RANDOM",
    }
}

wire_enum! {
    /// Cap on how long a match may run.
    LimitTime {
        NoSet => "NOSET",
        Short => "SHORT",
        Middle => "MIDDLE",
        Long => "LONG",
    }
}

wire_enum! {
    /// The room's state machine.
    ///
    /// ```text
    /// WAITING -> SETENV -> GAME -> RESULT -> (reset) -> WAITING
    /// ```
    ///
    /// `DISCONWAIT` and `RESULTWAIT` are side states entered while a disconnect
    /// is being resolved rather than stages of that cycle.
    ///
    /// The authority split is confirmed from the client's dispatcher: the move to
    /// `SETENV` is host-only, and the reset to `WAITING` is unconditional, since
    /// any peer may be the one that disconnects or detects a desync.
    RoomState {
        Waiting => "WAITING",
        SetEnv => "SETENV",
        Game => "GAME",
        Result => "RESULT",
        DisconWait => "DISCONWAIT",
        ResultWait => "RESULTWAIT",
    }
}

impl RoomState {
    /// The room status a World phase is shown as in a room list.
    ///
    /// INFERRED from the state names, as the PES 2021 room list does; the
    /// lists only ever carry a room outside the one who asks while it waits
    /// (`World` unlists a search room and a match under way), so the other
    /// values reach the members of the room itself.
    pub fn of_phase(phase: pes_world::model::MatchPhase) -> Self {
        use pes_world::model::MatchPhase as P;
        match phase {
            P::Idle => Self::Waiting,
            P::Ready | P::TeamSelect => Self::SetEnv,
            P::Playing => Self::Game,
            P::Finished | P::SeriesEnding => Self::Result,
        }
    }
}

wire_enum! {
    /// Where a match has got to. Eleven values, host-reported.
    MatchPhase {
        Entry => "ENTRY",
        First => "1ST",
        Break1 => "BREAK1",
        Second => "2ND",
        Break2 => "BREAK2",
        ExtraFirst => "EX1ST",
        Break3 => "BREAK3",
        ExtraSecond => "EX2ND",
        Break4 => "BREAK4",
        Penalties => "PK",
        End => "END",
    }
}

wire_enum! {
    /// Which team a player or event belongs to.
    Side {
        Home => "HOME",
        Away => "AWAY",
    }
}

wire_enum! {
    /// A booking.
    CardKind {
        Yellow => "YELLOW",
        Red => "RED",
    }
}

wire_enum! {
    /// Target framerate for one roster slot.
    Video {
        Frame50 => "FRAME_50",
        Frame60 => "FRAME_60",
    }
}

/// Room settings, as the host sets them and every member receives them.
///
/// The same nine fields travel in `CMD_SET_GAMEENV`, which the host sends, and
/// `CMD_WATCH_DECIDE_GAMEENV`, which everyone else receives. Two of them are raw
/// integers rather than enums: `ball_type` indexes the ball asset list and
/// `substitution` is a count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameEnv {
    pub cpu_level: CpuLevel,
    pub game_time: GameTime,
    pub injury: YesNo,
    pub condition: Condition,
    /// Index into the client's ball asset list. Not enum-backed.
    pub ball_type: i64,
    /// Extra time.
    pub ex_game: YesNo,
    /// Penalty shootout.
    pub pk_on_off: YesNo,
    /// Permitted substitutions. Not enum-backed.
    pub substitution: i64,
    pub limit_time: LimitTime,
}

impl Default for GameEnv {
    fn default() -> Self {
        Self {
            cpu_level: CpuLevel::Normal,
            game_time: GameTime::TenMinutes,
            injury: YesNo::No,
            condition: Condition::Normal,
            ball_type: 0,
            ex_game: YesNo::No,
            pk_on_off: YesNo::No,
            substitution: 3,
            limit_time: LimitTime::NoSet,
        }
    }
}

impl GameEnv {
    /// Field name of the record these travel in.
    pub const FIELD: &'static str = "game_env";

    /// Field names inside the record, in the order the recorded session carries
    /// them.
    ///
    /// Kept as one table because the reader and the writer have to agree on
    /// every spelling, and the client compares them as strings, so a wrong one
    /// is a setting that silently does not take.
    const CPU_LEVEL: &'static str = "cpuLevel";
    const GAME_TIME: &'static str = "gametime";
    const INJURY: &'static str = "injury";
    const CONDITION: &'static str = "condition";
    const BALL_TYPE: &'static str = "ball_type";
    const EX_GAME: &'static str = "exGame";
    const PK_ON_OFF: &'static str = "pkOnOff";
    const SUBSTITUTION: &'static str = "substitution";
    const LIMIT_TIME: &'static str = "limitTime";

    /// The nine settings as the record the wire carries.
    ///
    /// A nested record, `game_env={cpuLevel="NORMAL",...}`, and not nine dotted
    /// keys. An earlier version of this file wrote `game_env.cpuLevel` because
    /// nothing established how the sub-object was spelled; a recorded
    /// session settled it, and the nine field names inside it were
    /// already right. See `pes_proto::KvValue::Record`.
    pub fn record(&self) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_text(Self::CPU_LEVEL, self.cpu_level.as_str());
        r.set_text(Self::GAME_TIME, self.game_time.as_str());
        r.set_text(Self::INJURY, self.injury.as_str());
        r.set_text(Self::CONDITION, self.condition.as_str());
        r.set_num(Self::BALL_TYPE, self.ball_type);
        r.set_text(Self::EX_GAME, self.ex_game.as_str());
        r.set_text(Self::PK_ON_OFF, self.pk_on_off.as_str());
        r.set_num(Self::SUBSTITUTION, self.substitution);
        r.set_text(Self::LIMIT_TIME, self.limit_time.as_str());
        r
    }

    pub fn write_into(&self, out: &mut KvMessage) {
        out.set_record(Self::FIELD, self.record());
    }

    /// Read settings out of a request.
    ///
    /// Every field is optional and a missing or unrecognised one keeps the
    /// current value, because a host that sent eight of nine settings meant to
    /// change eight of them. A request with no `game_env` at all changes nothing,
    /// which is the same rule taken one level up.
    pub fn read_from(&mut self, request: &KvMessage) {
        let Some(env) = request.record(Self::FIELD) else {
            return;
        };
        if let Some(v) = env.text(Self::CPU_LEVEL).and_then(CpuLevel::parse) {
            self.cpu_level = v;
        }
        if let Some(v) = env.text(Self::GAME_TIME).and_then(GameTime::parse) {
            self.game_time = v;
        }
        if let Some(v) = env.text(Self::INJURY).and_then(YesNo::parse) {
            self.injury = v;
        }
        if let Some(v) = env.text(Self::CONDITION).and_then(Condition::parse) {
            self.condition = v;
        }
        if let Some(v) = env.num(Self::BALL_TYPE) {
            self.ball_type = v;
        }
        if let Some(v) = env.text(Self::EX_GAME).and_then(YesNo::parse) {
            self.ex_game = v;
        }
        if let Some(v) = env.text(Self::PK_ON_OFF).and_then(YesNo::parse) {
            self.pk_on_off = v;
        }
        if let Some(v) = env.num(Self::SUBSTITUTION) {
            self.substitution = v;
        }
        if let Some(v) = env.text(Self::LIMIT_TIME).and_then(LimitTime::parse) {
            self.limit_time = v;
        }
    }
}

/// The addresses a peer has to be reached on.
///
/// External and internal pairs, so a client on the same network as its peer can
/// use the internal one. Returned by `CMD_JOIN_ROOM` for the room's owner and by
/// `CMD_GET_IPANDPORT` for any named player. These four fields are the entirety
/// of what the server contributes to establishing a match.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PeerEndpoint {
    pub external_ip: String,
    pub external_port: u16,
    pub internal_ip: String,
    pub internal_port: u16,
}

impl PeerEndpoint {
    /// Write all four. `CMD_JOIN_ROOM` sends this shape.
    pub fn write_into(&self, out: &mut KvMessage) {
        out.set_text("ex_ip", &self.external_ip);
        out.set_num("ex_port", self.external_port as i64);
        out.set_text("in_ip", &self.internal_ip);
        out.set_num("in_port", self.internal_port as i64);
    }

    /// Write only the external pair. `CMD_GET_IPANDPORT` sends this shape, and
    /// the decompile is specific that it is only these two.
    pub fn write_external_into(&self, out: &mut KvMessage) {
        out.set_text("ex_ip", &self.external_ip);
        out.set_num("ex_port", self.external_port as i64);
    }
}

/// Who owns a room, as `CMD_JOIN_ROOM` reports them.
///
/// A nested sub-object, so its fields are `room_owner.name` and so on. `xuid` is
/// an Xbox identifier that a PC build has no use for; it is sent because the
/// client reads it, and zero is what a PC deployment has to put there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoomOwner {
    pub name: String,
    pub pid: i64,
    pub xuid: i64,
}

impl RoomOwner {
    pub const FIELD: &'static str = "room_owner";

    pub fn write_into(&self, out: &mut KvMessage) {
        out.set_text(&format!("{}.name", Self::FIELD), &self.name);
        out.set_num(&format!("{}.pid", Self::FIELD), self.pid);
        out.set_num(&format!("{}.xuid", Self::FIELD), self.xuid);
    }
}

/// Field whose presence tells the client a room was created.
///
/// Confirmed by name, and the decompile is explicit that the client treats the
/// field being there as success rather than reading `result`. So a refusal must
/// omit it, and a success must carry it.
pub const ROOM_ID: &str = "room_id";

/// The host's settings change.
pub const SET_GAMEENV: &str = "CMD_SET_GAMEENV";
/// The watch every room member reads settings from, and the name the push after
/// a change goes out under.
pub const WATCH_DECIDE_GAMEENV: &str = "CMD_WATCH_DECIDE_GAMEENV";
/// A player taking a slot in the match. Draws three pushes; see
/// [`crate::watches`].
pub const ENTRY_GAME: &str = "CMD_ENTRY_GAME";

/// `rqid` on a frame nobody asked for.
///
/// Zero, matching `pes_runtime::UNCORRELATED`. A client matches replies to
/// requests by this number, so an unsolicited frame carrying a real one would be
/// taken as the answer to whatever happened to be outstanding.
pub const UNSOLICITED_RQID: i64 = 0;

/// Commands the room context serves.
pub const ROOM_COMMANDS: &[&str] = &[
    "CMD_CREATEJOIN_ROOM",
    "CMD_JOIN_ROOM",
    "CMD_LEAVE_ROOM",
    "CMD_SET_GAMEENV",
    "CMD_SET_GUEST",
    "CMD_CHANGE_ROOMNAME",
    "CMD_KICK_ROOMMEMBER",
    "CMD_ENTRY_GAME",
    "CMD_GET_IPANDPORT",
    "CMD_UPDATE_ROOMSTATE",
    "CMD_WATCH_ROOMPLAYERLIST",
    // The three watches whose payloads are observed. See `crate::watches`.
    "CMD_WATCH_ENTRY_GAME",
    "CMD_WATCH_DECIDE_GAMEPLAYER",
    "CMD_WATCH_DECIDE_GAMEPLAYERENV",
    // Answered here rather than by the catalog's blanket watch rule, because
    // arming it draws a snapshot of the settings and the blanket rule sends a
    // bare acknowledgement. Two of the room's other watches genuinely draw
    // nothing; the difference is observed.
    "CMD_WATCH_DECIDE_GAMEENV",
];

/// Commands that cannot be answered without room state.
///
/// Each needs something only the `World` knows: an allocated room id, who owns a
/// room, or where a named player can be reached. They are refused rather than
/// answered with an invented value, because a client that is told a room exists
/// goes on to hole-punch at an address nobody is listening on, and diagnosing
/// that from the client is much harder than reading a refusal.
pub const NEEDS_WORLD: &[&str] = &["CMD_CREATEJOIN_ROOM", "CMD_JOIN_ROOM", "CMD_GET_IPANDPORT"];

/// The room context, without room state.
pub type RoomProfile = ContextService<RoomHandler>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomHandler {
    env: GameEnv,
    /// Who holds which slot in the room, for the watches that report it.
    ///
    /// `None` reports an empty room of the default size, which is what a handler
    /// with no room state can honestly say. Filling it is the World's job; these
    /// three fields are where that arrives.
    entry: Option<crate::watches::EntryGame>,
    players: Option<crate::watches::GamePlayers>,
    sides: Vec<crate::watches::SideInfo>,
}

impl RoomProfile {
    pub fn new(title: pes_proto::Title) -> Self {
        Self::bind(title, RoomHandler::default())
    }
}

impl RoomHandler {
    /// Report this roster from the room's watches.
    pub fn with_roster(
        mut self,
        entry: crate::watches::EntryGame,
        players: crate::watches::GamePlayers,
        sides: Vec<crate::watches::SideInfo>,
    ) -> Self {
        self.entry = Some(entry);
        self.players = Some(players);
        self.sides = sides;
        self
    }

    /// The settings a newly created room starts with.
    pub fn with_env(mut self, env: GameEnv) -> Self {
        self.env = env;
        self
    }

    pub fn env(&self) -> &GameEnv {
        &self.env
    }
}

impl ContextHandler for RoomHandler {
    fn context(&self) -> Context {
        // Rooms live in the lobby, which the client reaches through the menu
        // entry and tags either way. See `Context`.
        Context::Lobby
    }

    /// Chat too, because `VDPCHAT` is where this era puts text chat and chat is
    /// scoped to a room.
    ///
    /// **Observed**: a retail PES 2013 finishes registration and then opens a
    /// connection for the chat service. Advertising `VDPCHAT` and not binding it
    /// gave "Unable to connect."; leaving it out of the server list gave the
    /// same dialog, because the client wants the service either way. So this is
    /// a context the room handler serves rather than one to hide.
    fn serves(&self, context: Context) -> bool {
        matches!(context, Context::Lobby | Context::Menu | Context::Chat)
    }

    fn commands(&self) -> &'static [&'static str] {
        ROOM_COMMANDS
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        match command {
            // The decompile records no response read at all for these: bare, or
            // success and failure only.
            "CMD_LEAVE_ROOM"
            | "CMD_SET_GUEST"
            | "CMD_CHANGE_ROOMNAME"
            | "CMD_KICK_ROOMMEMBER"
            | "CMD_ENTRY_GAME"
            | "CMD_UPDATE_ROOMSTATE"
            | "CMD_WATCH_ROOMPLAYERLIST" => Some(Fidelity::Complete),
            // Every field of the settings record is observed and sent. What is
            // missing is whose settings they are, which is state and not
            // protocol. `CMD_SET_GAMEENV` was Complete on the strength of the
            // client reading only `result` from it; the recorded session carries a
            // second frame carrying the settings, so it is Full and no longer settled by
            // the acknowledgement alone.
            SET_GAMEENV | WATCH_DECIDE_GAMEENV => Some(Fidelity::Full),
            // Every field of every frame observed. What is missing is who is in
            // the room, which is state and not protocol. See `crate::watches`.
            crate::watches::WATCH_ENTRY_GAME
            | crate::watches::WATCH_DECIDE_GAMEPLAYER
            | crate::watches::WATCH_DECIDE_GAMEPLAYERENV => Some(Fidelity::Full),
            // Their layouts are resolved; what is missing is the state to fill
            // them from, which is a different gap and not a protocol one.
            other if NEEDS_WORLD.contains(&other) => Some(Fidelity::Partial),
            other if ROOM_COMMANDS.contains(&other) => Some(Fidelity::Partial),
            _ => None,
        }
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if !ROOM_COMMANDS.contains(&command) {
            return None;
        }
        if NEEDS_WORLD.contains(&command) {
            // Refused, and named, so the log says which of the three it was.
            return Some(envelope::reply_to(request, ResultCode::Refused));
        }
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        // Arming one of these answers with a snapshot, on the acknowledgement
        // itself. The other room watches answer with nothing at all; which does
        // which is observed rather than derived from the names.
        match command {
            crate::watches::WATCH_ENTRY_GAME => self.entry_game().write_into(&mut reply),
            crate::watches::WATCH_DECIDE_GAMEPLAYER => self.game_players().write_into(&mut reply),
            crate::watches::WATCH_DECIDE_GAMEPLAYERENV => {
                crate::watches::SideInfo::write_all(&self.sides, &mut reply)
            }
            _ => {}
        }
        if command == WATCH_DECIDE_GAMEENV {
            // Arming this watch answers with the settings as they stand, on the
            // acknowledgement itself. Two of the room watches draw no reply at
            // all and this one draws a snapshot; the difference is observed, not
            // derived from the name.
            self.gameenv_of(request).write_into(&mut reply);
        }
        Some(reply)
    }

    /// The push a host's settings change produces.
    ///
    /// `CMD_SET_GAMEENV` is answered twice: once under its own name, and once
    /// under `CMD_WATCH_DECIDE_GAMEENV` carrying the settings, which is how
    /// everyone in the room learns them. The second frame is unsolicited, so its
    /// `rqid` is zero rather than the request's: it answers a watch that was
    /// armed earlier, and echoing this request's number would make it look like
    /// the reply to something else.
    fn follow_up(&self, request: &KvMessage, _reply: &KvMessage) -> Vec<KvMessage> {
        match request.command() {
            Some(SET_GAMEENV) => {
                let mut push = crate::watches::push(WATCH_DECIDE_GAMEENV);
                self.gameenv_of(request).write_into(&mut push);
                vec![push]
            }
            // Entering the match republishes the whole roster: who holds which
            // slot, the roster again as two scalar arrays, and which side each
            // player is on. Three frames, in that order.
            Some(ENTRY_GAME) => crate::watches::entry_game_pushes(
                &self.entry_game(),
                &self.game_players(),
                &self.sides,
            ),
            _ => Vec::new(),
        }
    }
}

impl RoomHandler {
    /// The settings a request describes, over the defaults.
    ///
    /// This handler keeps no room state, so what it reports is what the request
    /// carried. That is the right answer for the host that just sent it and not
    /// for anyone else in the room, which is the gap the World closes; the wire
    /// shape is settled either way.
    fn gameenv_of(&self, request: &KvMessage) -> GameEnv {
        let mut env = GameEnv::default();
        env.read_from(request);
        env
    }

    /// The room's entry roster, or an empty room of the default size.
    fn entry_game(&self) -> crate::watches::EntryGame {
        self.entry.clone().unwrap_or_default()
    }

    /// The match roster, or an empty one.
    fn game_players(&self) -> crate::watches::GamePlayers {
        self.players.clone().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The spellings are the point. The client compares them as strings, so a
    /// wrong one is a silently ignored setting.
    #[test]
    fn every_enum_round_trips_through_its_exact_spelling() {
        macro_rules! check {
            ($t:ty) => {
                for v in <$t>::ALL {
                    assert_eq!(<$t>::parse(v.as_str()), Some(*v), "{v}");
                }
            };
        }
        check!(CpuLevel);
        check!(GameTime);
        check!(YesNo);
        check!(Condition);
        check!(LimitTime);
        check!(RoomState);
        check!(MatchPhase);
        check!(Side);
        check!(CardKind);
        check!(Video);
    }

    #[test]
    fn the_enums_have_the_counts_the_decompile_reports() {
        assert_eq!(CpuLevel::ALL.len(), 6);
        assert_eq!(GameTime::ALL.len(), 7);
        assert_eq!(RoomState::ALL.len(), 6);
        assert_eq!(MatchPhase::ALL.len(), 11);
        assert_eq!(CardKind::ALL.len(), 2, "confirmed two-value enum");
    }

    /// Two values that would be easy to write the obvious way and get wrong.
    #[test]
    fn the_awkward_spellings_are_exact() {
        assert_eq!(GameTime::FiveMinutes.as_str(), "5MINUTES");
        assert_eq!(MatchPhase::First.as_str(), "1ST");
        assert_eq!(MatchPhase::ExtraSecond.as_str(), "EX2ND");
        assert_eq!(Video::Frame50.as_str(), "FRAME_50");
        // The client's boolean is a word, not a number.
        assert_eq!(YesNo::Yes.as_str(), "YES");
    }

    #[test]
    fn an_unknown_value_is_rejected_rather_than_guessed_at() {
        assert_eq!(CpuLevel::parse("MEDIUM"), None);
        assert_eq!(YesNo::parse("1"), None);
        assert_eq!(MatchPhase::parse("FIRST"), None);
    }

    #[test]
    fn game_env_writes_all_nine_fields_under_its_sub_object() {
        let mut out = KvMessage::new();
        GameEnv::default().write_into(&mut out);
        assert_eq!(out.len(), 1, "one field on the message, holding a record");
        let env = out
            .record(GameEnv::FIELD)
            .expect("a nested record, not dotted keys");
        for field in [
            "cpuLevel",
            "gametime",
            "injury",
            "condition",
            "ball_type",
            "exGame",
            "pkOnOff",
            "substitution",
            "limitTime",
        ] {
            assert!(env.get(field).is_some(), "{field} is missing");
        }
        assert_eq!(env.len(), 9);
    }

    /// The defaults are the recorded session's, field for field. A brand-new
    /// room on a recorded session carries exactly this, which is why these are
    /// observed values and not house choices.
    #[test]
    fn the_default_settings_render_as_the_recorded_session_sends_them() {
        let mut out = KvMessage::new();
        GameEnv::default().write_into(&mut out);
        assert_eq!(
            out.to_payload(),
            "game_env={ball_type=0,condition=\"NORMAL\",cpuLevel=\"NORMAL\",\
exGame=\"NO\",gametime=\"10MINUTES\",injury=\"NO\",limitTime=\"NOSET\",\
pkOnOff=\"NO\",substitution=3}",
        );
    }

    #[test]
    fn game_env_round_trips() {
        let env = GameEnv {
            cpu_level: CpuLevel::Hardest,
            game_time: GameTime::ThirtyMinutes,
            injury: YesNo::Yes,
            condition: Condition::Random,
            ball_type: 7,
            ex_game: YesNo::Yes,
            pk_on_off: YesNo::Yes,
            substitution: 5,
            limit_time: LimitTime::Long,
        };
        let mut wire = KvMessage::new();
        env.write_into(&mut wire);
        let mut back = GameEnv::default();
        back.read_from(&wire);
        assert_eq!(back, env);
    }

    /// A host that sent eight of nine settings meant to change eight.
    #[test]
    fn a_partial_update_keeps_the_settings_it_did_not_mention() {
        let mut env = GameEnv {
            substitution: 5,
            ..Default::default()
        };
        let mut inner = KvMessage::new();
        inner.set_text("cpuLevel", "HARD");
        let mut update = KvMessage::new();
        update.set_record(GameEnv::FIELD, inner);
        env.read_from(&update);
        assert_eq!(env.cpu_level, CpuLevel::Hard);
        assert_eq!(env.substitution, 5, "untouched");
    }

    /// A value the client would not have sent is ignored rather than stored,
    /// because storing it would send it back out to every other member.
    #[test]
    fn an_unrecognised_setting_is_ignored_rather_than_stored() {
        let mut env = GameEnv::default();
        let mut inner = KvMessage::new();
        inner.set_text("cpuLevel", "IMPOSSIBLE");
        let mut update = KvMessage::new();
        update.set_record(GameEnv::FIELD, inner);
        env.read_from(&update);
        assert_eq!(env.cpu_level, CpuLevel::Normal, "kept the previous value");
    }

    /// The four fields that are the server's entire contribution to a match.
    #[test]
    fn a_peer_endpoint_writes_both_address_pairs() {
        let peer = PeerEndpoint {
            external_ip: "203.0.113.5".into(),
            external_port: 5730,
            internal_ip: "192.168.1.20".into(),
            internal_port: 5730,
        };
        let mut out = KvMessage::new();
        peer.write_into(&mut out);
        assert_eq!(out.text("ex_ip"), Some("203.0.113.5"));
        assert_eq!(out.num("ex_port"), Some(5730));
        assert_eq!(out.text("in_ip"), Some("192.168.1.20"));
        assert_eq!(out.num("in_port"), Some(5730));

        // `CMD_GET_IPANDPORT` sends only the external pair, and the decompile is
        // specific about that.
        let mut external = KvMessage::new();
        peer.write_external_into(&mut external);
        assert_eq!(external.len(), 2);
        assert_eq!(external.text("ex_ip"), Some("203.0.113.5"));
    }

    #[test]
    fn a_room_owner_writes_the_three_fields_the_client_reads() {
        let mut out = KvMessage::new();
        RoomOwner {
            name: "someone".into(),
            pid: 42,
            xuid: 0,
        }
        .write_into(&mut out);
        assert_eq!(out.text("room_owner.name"), Some("someone"));
        assert_eq!(out.num("room_owner.pid"), Some(42));
        assert_eq!(
            out.num("room_owner.xuid"),
            Some(0),
            "zero on a PC deployment"
        );
    }

    /// Three commands need room state and are refused rather than answered with
    /// an invented room id. See the module docs for why that is the safer of the
    /// two failures.
    #[test]
    fn the_three_commands_that_need_the_world_are_refused_by_name() {
        let handler = RoomHandler::default();
        let mut request = KvMessage::new();
        for command in NEEDS_WORLD {
            request.set_text(envelope::MSG, command);
            let reply = handler.answer(&request).expect("answered, not dropped");
            assert_eq!(
                reply.text(envelope::RESULT),
                Some("ERR_REFUSED"),
                "{command}"
            );
            assert_eq!(
                reply.command(),
                Some(*command),
                "named, so a log can say which"
            );
            assert_eq!(reply.get(ROOM_ID), None, "no room id without a room");
        }
    }

    #[test]
    fn the_rest_of_the_room_commands_are_answered() {
        let handler = RoomHandler::default();
        let mut request = KvMessage::new();
        for command in ROOM_COMMANDS.iter().filter(|c| !NEEDS_WORLD.contains(c)) {
            request.set_text(envelope::MSG, command);
            let reply = handler.answer(&request).unwrap();
            assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{command}");
        }
    }

    /// Twelve of fifteen are settled: seven because the client reads nothing from
    /// them, two carrying the settings record, and three carrying the room's
    /// rosters. Every field of all five is observed.
    #[test]
    fn twelve_room_answers_are_settled() {
        let handler = RoomHandler::default();
        assert_eq!(handler.settled().len(), 12, "of {}", ROOM_COMMANDS.len());
        for command in [
            crate::watches::WATCH_ENTRY_GAME,
            crate::watches::WATCH_DECIDE_GAMEPLAYER,
            crate::watches::WATCH_DECIDE_GAMEPLAYERENV,
        ] {
            assert_eq!(handler.fidelity(command), Some(Fidelity::Full), "{command}");
        }
        for command in [SET_GAMEENV, WATCH_DECIDE_GAMEENV] {
            assert_eq!(handler.fidelity(command), Some(Fidelity::Full), "{command}");
        }
        for command in NEEDS_WORLD {
            assert_eq!(
                handler.fidelity(command),
                Some(Fidelity::Partial),
                "{command}"
            );
        }
    }
}
