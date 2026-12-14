//! The records of `common/etc/pesdb/*.bin`, once unwrapped.
//!
//! Each file is a flat array of fixed-size little-endian records. Sizes and
//! the fields taken here are READ by inspection of PES 2021's own files
//! (`Data/dt10_x64.cpk` and `download/dt80_700E_x64.cpk`): every file's length
//! is an exact multiple of its record size, and the field named as an id is
//! unique across the file. What each field means is INFERRED unless said
//! otherwise. Only what this server uses is read. `Player.bin`'s packed
//! abilities at `+0x0f..+0x43` are read as the client converts them (see
//! [`parameters`]).

/// `Player.bin`: 312 bytes a record.
pub const PLAYER_RECORD: usize = 312;
/// `PlayerAssignment.bin`: 16 bytes a record.
pub const ASSIGNMENT_RECORD: usize = 16;
/// `Team.bin`: 1,532 bytes a record (663 records in `dt10`, 694 in `dt80_700E`).
pub const TEAM_RECORD: usize = 1532;
/// `Coach.bin`: 100 bytes a record.
pub const COACH_RECORD: usize = 100;
/// `MyclubCoach.bin`: 192 bytes a record (21 in both packs).
pub const MYCLUB_COACH_RECORD: usize = 192;

/// One player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    /// `+0x08`. The only field unique across the file, and the first
    /// record's value (557) sits on the record named `J.S. PARK`: INFERRED to
    /// be the `gameplayer_id` the client's myClub replies carry.
    pub id: u32,
    /// `+0xfb`, the longest of the three Latin spellings (`PARK JI-SUNG`).
    pub name: String,
    /// `+0x81`, the short spelling (`J.S. PARK`).
    pub short_name: String,
    /// The 108 values the client keeps for this player, as [`parameters`]
    /// reads them out of the record.
    pub parameters: [u8; PARAMETERS],
}

/// One player's place in one team.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Assignment {
    pub player_id: u32,
    pub team_id: u32,
    /// The low seven bits of the u16 at `+0x0c`: at most 98 in every team,
    /// INFERRED to be the shirt number.
    pub number: u8,
    /// The u16 at `+0x0c` shifted right by ten: in every one of the 692
    /// teams of `dt80_700E` these run 0 to n-1 exactly once each (READ),
    /// INFERRED to be the squad order.
    pub order: u8,
}

/// One team.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Team {
    /// `+0x08`, unique, and every `PlayerAssignment.bin` team id is one of
    /// them (READ).
    pub id: u32,
    /// `+0x170`, the English name (`IRELAND`, `LIVERPOOL R`).
    pub name: String,
    /// `+0x372`, three letters (`IRL`, `LIV`).
    pub short_name: String,
}

/// The bit PES 2021 sets on a `MyclubCoach.bin` record's `+0x00` to make the
/// `coach_id` it files that manager under. READ: the database loader
/// `0x1414f91f0` passes each record's `+0x00` through `0x1414c3560`
/// (`bts ecx,0x13`) before appending it to the manager table that the
/// lookup `0x1414c09b0` searches, while `Coach.bin` ids go in unchanged
/// (`0x1414f7ed0`). So ESPIMAS (`+0x00` = 6) is `coach_id` 524294 on the
/// wire, and a bare 6 names nobody. OBSERVED on a live client: a default
/// list of 6..27 showed blank names except 8, which is `Coach.bin`'s
/// ALEXANDRE GAMA.
pub const MYCLUB_COACH_ID_BIT: u32 = 0x8_0000;

/// The `coach_id` the client knows a `MyclubCoach.bin` record by.
pub fn myclub_coach_id(file_id: u32) -> u32 {
    file_id | MYCLUB_COACH_ID_BIT
}

/// One manager, from either manager file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coach {
    /// `+0x00` in both files, unique within its file. For `Coach.bin` this is
    /// the client's `coach_id`; for `MyclubCoach.bin` the client's id is
    /// [`myclub_coach_id`] of it, and the bare value keys `MyclubTactics.bin`
    /// (READ, `0x1414f91f0`).
    pub id: u32,
    /// `+0x36` in `Coach.bin`, `+0x08` in `MyclubCoach.bin`. The client shows
    /// `Coach.bin`'s `+0x36` (`+0x08` holds the Japanese spelling) and
    /// `MyclubCoach.bin`'s `+0x64`, a second copy of `+0x08` in every record
    /// of both packs (READ, `0x141ef6710`, `0x1414f91f0`).
    pub name: String,
}

/// How many values make a player's abilities on the wire and in the client:
/// a card's `level_info.parameters` and an item reply's `result_parameters`
/// must carry exactly this many (READ: the converter `0x14102ccb0` applies
/// an array only when its count is `0x6c`, and the setter `0x1414cc810`
/// takes indices below `0x6c`).
pub const PARAMETERS: usize = 108;

/// Index of the registered position, 0 GK to 12 CF (READ: the clamp in
/// `0x1414fd440` bounds it to 0..=12 against the records `0x1414fe270`
/// builds; the order GK CB LB RB DMF CMF LMF RMF AMF LWF RWF SS CF is the
/// game's own position order, INFERRED).
pub const REGISTERED_POSITION: usize = 0;

/// Position ratings, two bits each, at indices 1 to 13. `POSITION_RATING[r]`
/// is the index rated for registered position `r`. INFERRED from the
/// database: in every record of `dt10` (17,782 players) the index this maps a
/// player's registered position to holds 2, and GK's (13) is 2 only for
/// goalkeepers.
pub const POSITION_RATING: [usize; 13] = [13, 10, 11, 12, 6, 7, 8, 9, 5, 3, 4, 2, 1];

/// The highest position rating (READ: the field is two bits; every
/// registered position is rated 2, see [`POSITION_RATING`]).
pub const POSITION_RATING_MAX: u8 = 2;

/// The 25 abilities a training result raises, by the name of the key that
/// carries each in `traning_result`, and the parameter index it is added to.
/// READ: the reply decoder `0x141cbfb70` stores the keys in this order as 25
/// consecutive 32-bit values, and the result screen's `0x140d697e0` adds
/// value `k` to parameter `TRAINING_ABILITIES[k].1` through the getter
/// `0x1414cc040` and setter `0x1414cc810`. Each is a 7-bit field in
/// 40..=99 (the [`parameters`] clamp).
pub const TRAINING_ABILITIES: [(&str, usize); 25] = [
    ("m_offense_decision", 14),
    ("m_trap", 18),
    ("m_dribble", 17),
    ("m_ball_touch", 19),
    ("m_short_pass", 21),
    ("m_long_pass", 22),
    ("m_shot", 20),
    ("m_place_kicking", 26),
    ("m_ball_spin_control", 27),
    ("m_heading", 23),
    ("m_defense_decision", 15),
    ("m_intercept", 24),
    ("m_aggressiveness", 25),
    ("m_kick_power", 36),
    ("m_speed", 33),
    ("m_agility", 37),
    ("m_body_control", 35),
    ("m_body_balance", 34),
    ("m_jump", 38),
    ("m_gk_decision", 16),
    ("m_catching", 28),
    ("m_clearances", 29),
    ("m_collapsing", 30),
    ("m_deflecting", 31),
    ("m_stamina", 39),
];

/// The parameter indices of the five goalkeeping abilities in
/// [`TRAINING_ABILITIES`] (READ, by name).
const GK_ABILITIES: [&str; 5] = [
    "m_gk_decision",
    "m_catching",
    "m_clearances",
    "m_collapsing",
    "m_deflecting",
];

/// One player's strength: the mean of the abilities that matter for the
/// position they are registered at, in the 40 to 99 range of the abilities
/// themselves. A goalkeeper (registered position 0) is judged on the five
/// goalkeeping abilities, anyone else on the other twenty, so a goalkeeper
/// is not marked down for what an outfielder is asked to do. The abilities
/// are READ ([`TRAINING_ABILITIES`]); the selection and the mean are CHOSEN,
/// since the database holds no overall rating.
pub fn player_strength(parameters: &[u8; PARAMETERS]) -> u32 {
    let keeper = parameters[REGISTERED_POSITION] == 0;
    let picked: Vec<u32> = TRAINING_ABILITIES
        .iter()
        .filter(|(name, _)| GK_ABILITIES.contains(name) == keeper)
        .map(|(_, index)| u32::from(parameters[*index]))
        .collect();
    let n = picked.len() as u32;
    (picked.iter().sum::<u32>() + n / 2) / n
}

/// Where one parameter sits in a `Player.bin` record.
struct Field {
    /// First bit, counted little-endian from the record's first byte.
    bit: u16,
    len: u8,
    /// Added to the stored bits, in 8-bit arithmetic.
    add: u8,
    /// Bits the client's setter keeps (`0x1414cc810`).
    width: u8,
    /// The bounds `0x1414fd440` holds the value to after conversion.
    clamp: Option<(u8, u8)>,
}

/// The client's conversion of a `Player.bin` record into its 108 values.
///
/// READ: the database loader (`0x1414f9f70`, file index 15, `Player.bin`,
/// 0x138-byte records gathered by `0x1414f5b30`) converts each record with
/// `0x1414fde90`, which calls `0x1414cd260(dst, record, 0)`: one call of the
/// setter `0x1414cc810` per index, each value a bit field of the record plus
/// a constant (40 for the 26 six-bit abilities, 100 for height, 30 for
/// weight, 15 for age). The rows below were taken by running that function on
/// records with one bit set at a time, then checked against it on 300 random
/// records. `0x1414fd440` then clamps the indices listed with bounds against
/// two records `0x1414fe270` builds with `0x1414cd260` modes 1 and 2 (the
/// minimum and maximum, with index 45 at 15..=63 and index 0 at 0..=12).
const FIELDS: [Field; PARAMETERS] = [
    Field {
        bit: 434,
        len: 4,
        add: 0,
        width: 4,
        clamp: Some((0, 12)),
    }, // 0
    Field {
        bit: 470,
        len: 2,
        add: 0,
        width: 2,
        clamp: None,
    }, // 1
    Field {
        bit: 478,
        len: 2,
        add: 0,
        width: 2,
        clamp: None,
    }, // 2
    Field {
        bit: 472,
        len: 2,
        add: 0,
        width: 2,
        clamp: None,
    }, // 3
    Field {
        bit: 476,
        len: 2,
        add: 0,
        width: 2,
        clamp: None,
    }, // 4
    Field {
        bit: 464,
        len: 2,
        add: 0,
        width: 2,
        clamp: None,
    }, // 5
    Field {
        bit: 414,
        len: 2,
        add: 0,
        width: 2,
        clamp: None,
    }, // 6
    Field {
        bit: 456,
        len: 2,
        add: 0,
        width: 2,
        clamp: None,
    }, // 7
    Field {
        bit: 466,
        len: 2,
        add: 0,
        width: 2,
        clamp: None,
    }, // 8
    Field {
        bit: 460,
        len: 2,
        add: 0,
        width: 2,
        clamp: None,
    }, // 9
    Field {
        bit: 468,
        len: 2,
        add: 0,
        width: 2,
        clamp: None,
    }, // 10
    Field {
        bit: 318,
        len: 2,
        add: 0,
        width: 2,
        clamp: None,
    }, // 11
    Field {
        bit: 474,
        len: 2,
        add: 0,
        width: 2,
        clamp: None,
    }, // 12
    Field {
        bit: 350,
        len: 2,
        add: 0,
        width: 2,
        clamp: None,
    }, // 13
    Field {
        bit: 370,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 14
    Field {
        bit: 275,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 15
    Field {
        bit: 326,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 16
    Field {
        bit: 352,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 17
    Field {
        bit: 281,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 18
    Field {
        bit: 416,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 19
    Field {
        bit: 396,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 20
    Field {
        bit: 263,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 21
    Field {
        bit: 402,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 22
    Field {
        bit: 288,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 23
    Field {
        bit: 312,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 24
    Field {
        bit: 384,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 25
    Field {
        bit: 250,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 26
    Field {
        bit: 332,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 27
    Field {
        bit: 364,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 28
    Field {
        bit: 269,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 29
    Field {
        bit: 320,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 30
    Field {
        bit: 300,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 31
    Field {
        bit: 462,
        len: 2,
        add: 0,
        width: 2,
        clamp: Some((0, 3)),
    }, // 32
    Field {
        bit: 306,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 33
    Field {
        bit: 390,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 34
    Field {
        bit: 376,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 35
    Field {
        bit: 358,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 36
    Field {
        bit: 344,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 37
    Field {
        bit: 294,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 38
    Field {
        bit: 338,
        len: 6,
        add: 40,
        width: 7,
        clamp: Some((40, 99)),
    }, // 39
    Field {
        bit: 438,
        len: 3,
        add: 0,
        width: 3,
        clamp: Some((0, 7)),
    }, // 40
    Field {
        bit: 458,
        len: 2,
        add: 0,
        width: 2,
        clamp: Some((0, 2)),
    }, // 41
    Field {
        bit: 514,
        len: 1,
        add: 0,
        width: 1,
        clamp: Some((0, 1)),
    }, // 42
    Field {
        bit: 509,
        len: 1,
        add: 0,
        width: 1,
        clamp: Some((0, 1)),
    }, // 43
    Field {
        bit: 454,
        len: 2,
        add: 0,
        width: 2,
        clamp: Some((0, 3)),
    }, // 44
    Field {
        bit: 408,
        len: 6,
        add: 15,
        width: 6,
        clamp: Some((15, 63)),
    }, // 45
    Field {
        bit: 216,
        len: 8,
        add: 100,
        width: 8,
        clamp: Some((100, 250)),
    }, // 46
    Field {
        bit: 256,
        len: 7,
        add: 30,
        width: 8,
        clamp: Some((30, 150)),
    }, // 47
    Field {
        bit: 451,
        len: 3,
        add: 0,
        width: 3,
        clamp: Some((0, 7)),
    }, // 48
    Field {
        bit: 382,
        len: 2,
        add: 0,
        width: 2,
        clamp: Some((0, 2)),
    }, // 49
    Field {
        bit: 480,
        len: 2,
        add: 0,
        width: 2,
        clamp: Some((0, 2)),
    }, // 50
    Field {
        bit: 441,
        len: 3,
        add: 0,
        width: 3,
        clamp: Some((0, 4)),
    }, // 51
    Field {
        bit: 426,
        len: 4,
        add: 0,
        width: 4,
        clamp: Some((0, 9)),
    }, // 52
    Field {
        bit: 448,
        len: 3,
        add: 0,
        width: 3,
        clamp: Some((0, 4)),
    }, // 53
    Field {
        bit: 430,
        len: 4,
        add: 0,
        width: 4,
        clamp: Some((0, 9)),
    }, // 54
    Field {
        bit: 123,
        len: 5,
        add: 0,
        width: 5,
        clamp: Some((0, 19)),
    }, // 55
    Field {
        bit: 444,
        len: 3,
        add: 0,
        width: 3,
        clamp: Some((0, 6)),
    }, // 56
    Field {
        bit: 422,
        len: 4,
        add: 0,
        width: 4,
        clamp: Some((0, 9)),
    }, // 57
    Field {
        bit: 242,
        len: 8,
        add: 0,
        width: 8,
        clamp: Some((0, 162)),
    }, // 58
    Field {
        bit: 155,
        len: 5,
        add: 0,
        width: 5,
        clamp: None,
    }, // 59
    Field {
        bit: 489,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 60
    Field {
        bit: 531,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 61
    Field {
        bit: 526,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 62
    Field {
        bit: 510,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 63
    Field {
        bit: 529,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 64
    Field {
        bit: 447,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 65
    Field {
        bit: 520,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 66
    Field {
        bit: 519,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 67
    Field {
        bit: 485,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 68
    Field {
        bit: 497,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 69
    Field {
        bit: 482,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 70
    Field {
        bit: 528,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 71
    Field {
        bit: 525,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 72
    Field {
        bit: 495,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 73
    Field {
        bit: 527,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 74
    Field {
        bit: 513,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 75
    Field {
        bit: 524,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 76
    Field {
        bit: 505,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 77
    Field {
        bit: 511,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 78
    Field {
        bit: 507,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 79
    Field {
        bit: 484,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 80
    Field {
        bit: 483,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 81
    Field {
        bit: 493,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 82
    Field {
        bit: 515,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 83
    Field {
        bit: 488,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 84
    Field {
        bit: 490,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 85
    Field {
        bit: 521,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 86
    Field {
        bit: 522,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 87
    Field {
        bit: 491,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 88
    Field {
        bit: 504,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 89
    Field {
        bit: 517,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 90
    Field {
        bit: 530,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 91
    Field {
        bit: 492,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 92
    Field {
        bit: 516,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 93
    Field {
        bit: 486,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 94
    Field {
        bit: 512,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 95
    Field {
        bit: 501,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 96
    Field {
        bit: 502,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 97
    Field {
        bit: 506,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 98
    Field {
        bit: 500,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 99
    Field {
        bit: 494,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 100
    Field {
        bit: 499,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 101
    Field {
        bit: 496,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 102
    Field {
        bit: 503,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 103
    Field {
        bit: 523,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 104
    Field {
        bit: 287,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 105
    Field {
        bit: 518,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 106
    Field {
        bit: 487,
        len: 1,
        add: 0,
        width: 1,
        clamp: None,
    }, // 107
];

/// A player's 108 values from its `Player.bin` record, as the client holds
/// them before anything the server sends replaces them (`0x14101d600` takes
/// this record and applies a card's `parameters` over it only when sent).
pub fn parameters(record: &[u8]) -> [u8; PARAMETERS] {
    let mut out = [0u8; PARAMETERS];
    for (v, f) in out.iter_mut().zip(FIELDS.iter()) {
        let mut raw: u32 = 0;
        for k in 0..u32::from(f.len) {
            let bit = usize::from(f.bit) + k as usize;
            if record.get(bit / 8).is_some_and(|b| b >> (bit % 8) & 1 == 1) {
                raw |= 1 << k;
            }
        }
        let mut value = (raw as u8).wrapping_add(f.add) & (((1u16 << f.width) - 1) as u8);
        if let Some((lo, hi)) = f.clamp {
            value = value.clamp(lo, hi);
        }
        *v = value;
    }
    out
}

fn u32_at(r: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(r[at..at + 4].try_into().expect("four bytes"))
}

/// A NUL-terminated string in a fixed field.
fn text_at(r: &[u8], at: usize, len: usize) -> String {
    let field = &r[at..(at + len).min(r.len())];
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

fn records<'a>(
    data: &'a [u8],
    size: usize,
    file: &str,
) -> Result<std::slice::ChunksExact<'a, u8>, String> {
    if !data.len().is_multiple_of(size) {
        return Err(format!(
            "{file} is {} bytes, not a whole number of {size}-byte records",
            data.len()
        ));
    }
    Ok(data.chunks_exact(size))
}

pub fn players(data: &[u8]) -> Result<Vec<Player>, String> {
    Ok(records(data, PLAYER_RECORD, "Player.bin")?
        .map(|r| Player {
            id: u32_at(r, 0x08),
            name: text_at(r, 0xfb, 0x3d),
            short_name: text_at(r, 0x81, 0x3d),
            parameters: parameters(r),
        })
        .collect())
}

pub fn assignments(data: &[u8]) -> Result<Vec<Assignment>, String> {
    Ok(records(data, ASSIGNMENT_RECORD, "PlayerAssignment.bin")?
        .map(|r| {
            let packed = u16::from_le_bytes([r[12], r[13]]);
            Assignment {
                player_id: u32_at(r, 4),
                team_id: u32_at(r, 8),
                number: (packed & 0x7f) as u8,
                order: (packed >> 10) as u8,
            }
        })
        .collect())
}

pub fn teams(data: &[u8]) -> Result<Vec<Team>, String> {
    Ok(records(data, TEAM_RECORD, "Team.bin")?
        .map(|r| Team {
            id: u32_at(r, 0x08),
            name: text_at(r, 0x170, 0x46),
            short_name: text_at(r, 0x372, 8),
        })
        .collect())
}

pub fn coaches(data: &[u8]) -> Result<Vec<Coach>, String> {
    Ok(records(data, COACH_RECORD, "Coach.bin")?
        .map(|r| Coach {
            id: u32_at(r, 0),
            name: text_at(r, 0x36, 0x2e),
        })
        .collect())
}

pub fn myclub_coaches(data: &[u8]) -> Result<Vec<Coach>, String> {
    Ok(records(data, MYCLUB_COACH_RECORD, "MyclubCoach.bin")?
        .map(|r| Coach {
            id: u32_at(r, 0),
            name: text_at(r, 0x08, 0x2e),
        })
        .collect())
}

/// Writers for tests: records in the layout the readers above take, every
/// other byte zero.
pub mod fixture {
    use super::*;

    fn put_text(r: &mut [u8], at: usize, text: &str) {
        r[at..at + text.len()].copy_from_slice(text.as_bytes());
    }

    pub fn player(id: u32, name: &str) -> Vec<u8> {
        let mut r = vec![0u8; PLAYER_RECORD];
        r[8..12].copy_from_slice(&id.to_le_bytes());
        put_text(&mut r, 0x81, name);
        put_text(&mut r, 0xfb, name);
        r
    }

    pub fn assignment(entry: u32, player_id: u32, team_id: u32, number: u8, order: u8) -> Vec<u8> {
        let mut r = vec![0u8; ASSIGNMENT_RECORD];
        r[0..4].copy_from_slice(&entry.to_le_bytes());
        r[4..8].copy_from_slice(&player_id.to_le_bytes());
        r[8..12].copy_from_slice(&team_id.to_le_bytes());
        let packed = u16::from(number & 0x7f) | (u16::from(order) << 10);
        r[12..14].copy_from_slice(&packed.to_le_bytes());
        r
    }

    pub fn team(id: u32, name: &str, short: &str) -> Vec<u8> {
        let mut r = vec![0u8; TEAM_RECORD];
        r[8..12].copy_from_slice(&id.to_le_bytes());
        put_text(&mut r, 0x170, name);
        put_text(&mut r, 0x372, short);
        r
    }

    pub fn coach(id: u32, name: &str) -> Vec<u8> {
        let mut r = vec![0u8; COACH_RECORD];
        r[0..4].copy_from_slice(&id.to_le_bytes());
        put_text(&mut r, 0x36, name);
        r
    }

    pub fn myclub_coach(id: u32, name: &str) -> Vec<u8> {
        let mut r = vec![0u8; MYCLUB_COACH_RECORD];
        r[0..4].copy_from_slice(&id.to_le_bytes());
        put_text(&mut r, 0x08, name);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_read_back_what_the_fixtures_wrote() {
        let p = players(&[fixture::player(557, "PARK"), fixture::player(729, "KEANE")].concat())
            .unwrap();
        assert_eq!(
            (p[1].id, p[1].name.as_str(), p[1].short_name.as_str()),
            (729, "KEANE", "KEANE")
        );
        let a = assignments(&fixture::assignment(1, 557, 103, 13, 4)).unwrap();
        assert_eq!(
            a[0],
            Assignment {
                player_id: 557,
                team_id: 103,
                number: 13,
                order: 4
            }
        );
        let t = teams(&fixture::team(103, "LIVERPOOL R", "LIV")).unwrap();
        assert_eq!(
            (t[0].id, t[0].name.as_str(), t[0].short_name.as_str()),
            (103, "LIVERPOOL R", "LIV")
        );
        assert_eq!(
            myclub_coaches(&fixture::myclub_coach(6, "ESPIMAS")).unwrap()[0].name,
            "ESPIMAS"
        );
        assert_eq!(coaches(&fixture::coach(2, "JORGE JESUS")).unwrap()[0].id, 2);
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// Two synthetic records (random bytes, not game data) and the values the
    /// client's own conversion `0x1414cd260` gave for them when run, with
    /// `0x1414fd440`'s clamp applied.
    #[test]
    fn parameters_match_the_clients_conversion() {
        let cases: [(&str, [u8; PARAMETERS]); 2] = [
            (
                "d667dba18b463fe0a208f97179931050454b7913e9e3292ad40dbe1aacb78c4b0d88d3ae771d339aeaa270a3fff5d5f5478656ab5fcc65b11cfb383efb7671781da58a38",
                [9, 0, 0, 2, 3, 0, 2, 3, 2, 3, 3, 2, 3, 2, 93, 66, 51, 99, 63, 71, 80, 56, 61, 95, 66, 47, 58, 50, 71, 68, 82, 89, 3, 52, 65, 93, 63, 75, 93, 68, 5, 2, 1, 1, 0, 58, 126, 43, 3, 2, 2, 0, 3, 4, 7, 10, 3, 1, 162, 2, 1, 1, 0, 1, 1, 1, 1, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 1, 1, 1, 1, 0, 1, 0, 1, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 0, 1, 1, 0, 1, 0, 0, 1, 0, 1],
            ),
            (
                "767948e72247010589c1e23a31c12bd4cf3f666d94a75eb1d2420d4613152ce49573b2389423a1f6ee6d65c6446f2da16d229dd7b179ed481b580273ef8f4b5aa11c1381",
                [11, 0, 1, 3, 3, 2, 3, 0, 0, 1, 0, 3, 0, 3, 51, 62, 95, 44, 68, 89, 58, 79, 79, 60, 94, 85, 97, 62, 62, 59, 86, 58, 1, 80, 49, 73, 99, 46, 54, 65, 3, 2, 0, 0, 0, 38, 170, 51, 3, 2, 2, 4, 9, 3, 5, 19, 4, 6, 11, 13, 1, 0, 0, 1, 1, 0, 0, 1, 1, 1, 1, 1, 0, 1, 0, 0, 1, 1, 0, 1, 0, 1, 0, 0, 1, 1, 0, 1, 1, 0, 1, 0, 0, 0, 1, 1, 0, 1, 0, 0, 0, 1, 1, 0, 1, 0, 0, 1],
            ),
        ];
        for (prefix, want) in cases {
            let mut r = hex(prefix);
            r.resize(PLAYER_RECORD, 0);
            assert_eq!(parameters(&r), want);
        }
    }

    #[test]
    fn an_empty_record_converts_to_the_lowest_values() {
        let p = parameters(&[0u8; PLAYER_RECORD]);
        assert!(TRAINING_ABILITIES.iter().all(|(_, i)| p[*i] == 40));
        assert_eq!(
            (p[45], p[46], p[47]),
            (15, 100, 30),
            "age, height and weight"
        );
        assert_eq!(p[REGISTERED_POSITION], 0);
    }

    #[test]
    fn a_player_record_carries_its_parameters() {
        let mut r = fixture::player(7511, "MESSI");
        // Height: the byte at +0x1b plus 100.
        r[0x1b] = 70;
        assert_eq!(players(&r).unwrap()[0].parameters[46], 170);
    }

    #[test]
    fn a_myclub_manager_is_known_to_the_client_with_bit_19_set() {
        assert_eq!(myclub_coach_id(6), 524_294);
        assert_eq!(myclub_coach_id(27), 0x8_001b);
    }

    #[test]
    fn a_partial_record_is_refused_with_the_file_named() {
        let err = players(&[0u8; PLAYER_RECORD + 1]).unwrap_err();
        assert!(err.contains("Player.bin"), "{err}");
    }

    fn params(position: u8, level: u8, keeper_level: u8) -> [u8; PARAMETERS] {
        let mut p = [level; PARAMETERS];
        for (name, index) in TRAINING_ABILITIES {
            if GK_ABILITIES.contains(&name) {
                p[index] = keeper_level;
            }
        }
        p[REGISTERED_POSITION] = position;
        p
    }

    #[test]
    fn a_keeper_is_judged_on_keeping_and_an_outfielder_on_the_rest() {
        assert_eq!(player_strength(&params(0, 50, 90)), 90);
        assert_eq!(player_strength(&params(4, 70, 41)), 70);
    }

    #[test]
    fn a_team_is_its_first_eleven_by_squad_order() {
        let player = |id: u32, level: u8| Player {
            id,
            name: String::new(),
            short_name: String::new(),
            parameters: params(4, level, 40),
        };
        let mut db = crate::Database::default();
        // Twelve players; the twelfth has the highest squad order and is a
        // star who must not count.
        for id in 0..12u32 {
            db.players.push(player(id, if id == 11 { 99 } else { 60 }));
            db.assignments.push(Assignment {
                player_id: id,
                team_id: 7,
                number: id as u8,
                order: id as u8,
            });
        }
        // A short squad is unrated.
        db.assignments.push(Assignment {
            player_id: 0,
            team_id: 8,
            number: 1,
            order: 0,
        });
        let strengths = db.team_strengths();
        assert_eq!(strengths.get(&7), Some(&60));
        assert_eq!(strengths.get(&8), None);
    }
}
