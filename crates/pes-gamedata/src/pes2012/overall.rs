//! PES 2012's own player rating, the number its Sign Player list prints beside
//! a name.
//!
//! READ in the executable (`pes2012.exe`, not packed). The Master League
//! Online market's list worker ("PREPARE MLO PLAYER SEARCH", 0x6b3760) looks
//! each player up in the client's database, copies the record's block from
//! +0x78 into a 0x30-byte player struct (0xd7e710), reads the registered
//! position with field 2 of the field getter (0x11a52c0), and stores
//! `0xd41460(struct, position)` as the row's rating (0x6b391e). 0xd41460
//! sends a position of 15 or more to 13, maps the position to a class through
//! the byte table at 0x1559628 (`0 4 3 8 9 12 19 22 23 26 29 30 33 38 0`) and
//! jumps to the rating at 0xd3ebd0, which dispatches the class to one of
//! several straight-line blocks. A block is a sum in single precision:
//!
//! - a bonus when the registered position (field 2) is the block's own,
//! - flag fields times a weight (`Flag`), and
//! - an ability above 50 times a weight (`Excess`, `max(ability - 50, 0)`),
//!
//! accumulated term by term, rounded to `f32` after each (the code stores the
//! running sum with `fstp dword`), then clamped to 1 through 109 (constants at
//! 0x1561fe0) and truncated after adding 0.5 (0xd4140f onward, `_ftol` at
//! 0x97dc60).
//!
//! The field getter (0x11a52c0, a switch over 95 ids) reads a bit field of the
//! block and caps it at the entry of the table at 0x1549060 (99 for an
//! ability, 1 for a flag, 14 for the position). [`FIELDS`] carries the ids
//! the rating reads.
//!
//! The terms below were not typed from the decompiler, whose x87 output loses
//! the stack: they were extracted by running the disassembly of 0xd3ebd0
//! symbolically (an x87 stack of expressions, forking at each compare and
//! merging where the branches meet) for each of the 14 classes the byte table
//! reaches, which yields the constants and the order of the additions exactly.
//!
//! OBSERVED by running the executable's own code (0xd41460 emulated, the
//! image loaded unchanged): 60,000 random blocks with random positions agreed
//! with this module, and so did every record of a retail install (see
//! `pes2012::tests`). The tests below carry 62 blocks with the values that run
//! produced.

/// Bytes of the record the rating reads, from +0x78.
pub const BLOCK_LEN: usize = 44;
/// Offset of that block in a player record.
pub const BLOCK_AT: usize = 0x78;

/// The getter id of the registered position.
const POSITION: u8 = 2;

/// One bit field of the block, as the getter 0x11a52c0 reads it.
struct FieldSpec {
    id: u8,
    /// Byte offset of the integer the field is cut from.
    offset: usize,
    /// Width of that integer, 1, 2 or 4 bytes little endian.
    bytes: usize,
    shift: u32,
    mask: u32,
    /// The table at 0x1549060: a larger value reads as this.
    cap: u32,
}

#[derive(Clone, Copy)]
enum Step {
    /// `weight * field`.
    Flag(u8, f32),
    /// `weight * max(field - 50, 0)`.
    Excess(u8, f32),
}
use Step::{Excess, Flag};

struct Class {
    bonus_position: u32,
    bonus: f32,
    steps: &'static [Step],
}

const FIELDS: [FieldSpec; 34] = [
    FieldSpec {
        id: 2,
        offset: 0,
        bytes: 4,
        shift: 12,
        mask: 0xf,
        cap: 14,
    },
    FieldSpec {
        id: 3,
        offset: 12,
        bytes: 4,
        shift: 15,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 4,
        offset: 12,
        bytes: 4,
        shift: 7,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 5,
        offset: 20,
        bytes: 4,
        shift: 7,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 6,
        offset: 20,
        bytes: 4,
        shift: 23,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 7,
        offset: 8,
        bytes: 4,
        shift: 23,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 8,
        offset: 16,
        bytes: 4,
        shift: 15,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 9,
        offset: 16,
        bytes: 4,
        shift: 23,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 10,
        offset: 8,
        bytes: 4,
        shift: 7,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 11,
        offset: 4,
        bytes: 4,
        shift: 23,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 12,
        offset: 12,
        bytes: 4,
        shift: 31,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 13,
        offset: 16,
        bytes: 4,
        shift: 7,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 14,
        offset: 4,
        bytes: 4,
        shift: 7,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 15,
        offset: 0,
        bytes: 4,
        shift: 31,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 16,
        offset: 0,
        bytes: 4,
        shift: 23,
        mask: 0x1,
        cap: 1,
    },
    FieldSpec {
        id: 17,
        offset: 2,
        bytes: 2,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 18,
        offset: 3,
        bytes: 1,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 19,
        offset: 20,
        bytes: 4,
        shift: 8,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 20,
        offset: 10,
        bytes: 2,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 21,
        offset: 12,
        bytes: 4,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 22,
        offset: 12,
        bytes: 4,
        shift: 8,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 23,
        offset: 14,
        bytes: 2,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 24,
        offset: 15,
        bytes: 1,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 25,
        offset: 16,
        bytes: 4,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 28,
        offset: 24,
        bytes: 4,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 31,
        offset: 27,
        bytes: 1,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 32,
        offset: 8,
        bytes: 4,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 33,
        offset: 8,
        bytes: 4,
        shift: 8,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 34,
        offset: 11,
        bytes: 1,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 35,
        offset: 6,
        bytes: 2,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 36,
        offset: 4,
        bytes: 4,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 37,
        offset: 4,
        bytes: 4,
        shift: 8,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 38,
        offset: 16,
        bytes: 4,
        shift: 8,
        mask: 0x7f,
        cap: 99,
    },
    FieldSpec {
        id: 39,
        offset: 22,
        bytes: 2,
        shift: 0,
        mask: 0x7f,
        cap: 99,
    },
];

/// One block per registered position 0 to 13, in the order of the position-to-class byte table.
const CLASSES: [Class; 14] = [
    // position 0, class 0
    Class {
        bonus_position: 0,
        bonus: 1e+01,
        steps: &[
            Flag(16, 3e+01),
            Excess(36, 0.22),
            Excess(32, 0.35),
            Excess(31, 0.5),
            Excess(33, 0.16),
        ],
    },
    // position 1, class 4
    Class {
        bonus_position: 1,
        bonus: 5.0,
        steps: &[
            Flag(15, 2e+01),
            Excess(18, 0.45),
            Excess(36, 0.45),
            Excess(39, 0.29),
            Excess(37, 0.3),
            Excess(35, 0.2),
            Excess(19, 0.1),
        ],
    },
    // position 2, class 3
    Class {
        bonus_position: 2,
        bonus: 5.0,
        steps: &[
            Flag(14, 2e+01),
            Excess(18, 0.48),
            Excess(36, 0.44),
            Excess(39, 0.29),
            Excess(37, 0.3),
            Excess(35, 0.1),
            Excess(32, 0.17),
        ],
    },
    // position 3, class 8
    Class {
        bonus_position: 3,
        bonus: 5.0,
        steps: &[
            Flag(12, 2e+01),
            Excess(35, 0.22),
            Excess(33, 0.15),
            Excess(20, 0.25),
            Excess(34, 0.25),
            Excess(23, 0.2),
            Excess(24, 0.15),
            Excess(32, 0.12),
            Excess(36, 0.15),
            Excess(37, 0.21),
            Excess(17, 0.14),
            Excess(18, 0.2),
        ],
    },
    // position 4, class 9
    Class {
        bonus_position: 4,
        bonus: 5.0,
        steps: &[
            Flag(13, 2e+01),
            Excess(35, 0.22),
            Excess(33, 0.15),
            Excess(20, 0.25),
            Excess(34, 0.25),
            Excess(23, 0.2),
            Excess(24, 0.15),
            Excess(32, 0.12),
            Excess(36, 0.15),
            Excess(37, 0.21),
            Excess(17, 0.14),
            Excess(18, 0.2),
        ],
    },
    // position 5, class 12
    Class {
        bonus_position: 5,
        bonus: 1.0,
        steps: &[
            Flag(11, 15.0),
            Excess(36, 0.18),
            Excess(37, 0.35),
            Excess(39, 0.06),
            Excess(23, 0.25),
            Excess(24, 0.25),
            Excess(20, 0.15),
            Excess(34, 0.15),
            Excess(17, 0.1),
            Excess(18, 0.24),
            Excess(21, 0.2),
            Excess(22, 0.2),
            Excess(28, 0.1),
        ],
    },
    // position 6, class 19
    Class {
        bonus_position: 6,
        bonus: 1.0,
        steps: &[
            Flag(10, 15.0),
            Excess(37, 0.33),
            Excess(28, 0.12),
            Excess(21, 0.22),
            Excess(22, 0.2),
            Excess(23, 0.22),
            Excess(24, 0.14),
            Excess(36, 0.21),
            Excess(17, 0.1),
            Excess(18, 0.17),
            Excess(20, 0.28),
            Excess(34, 0.25),
        ],
    },
    // position 7, class 22
    Class {
        bonus_position: 7,
        bonus: 1.0,
        steps: &[
            Flag(8, 15.0),
            Excess(28, 0.05),
            Excess(21, 0.11),
            Excess(22, 0.11),
            Excess(23, 0.24),
            Excess(24, 0.1),
            Excess(20, 0.2),
            Excess(34, 0.22),
            Excess(33, 0.25),
            Excess(35, 0.3),
            Excess(17, 0.21),
            Excess(36, 0.14),
            Excess(37, 0.2),
        ],
    },
    // position 8, class 23
    Class {
        bonus_position: 8,
        bonus: 1.0,
        steps: &[
            Flag(9, 15.0),
            Excess(28, 0.05),
            Excess(21, 0.11),
            Excess(22, 0.11),
            Excess(23, 0.24),
            Excess(24, 0.1),
            Excess(20, 0.2),
            Excess(34, 0.22),
            Excess(33, 0.25),
            Excess(35, 0.3),
            Excess(17, 0.21),
            Excess(36, 0.14),
            Excess(37, 0.2),
        ],
    },
    // position 9, class 26
    Class {
        bonus_position: 9,
        bonus: 1.0,
        steps: &[
            Flag(7, 1e+01),
            Excess(21, 0.25),
            Excess(22, 0.25),
            Excess(23, 0.1),
            Excess(24, 0.1),
            Excess(28, 0.28),
            Excess(17, 0.2),
            Excess(36, 0.15),
            Excess(35, 0.15),
            Excess(20, 0.24),
            Excess(34, 0.15),
            Excess(37, 0.2),
            Excess(38, 0.1),
        ],
    },
    // position 10, class 29
    Class {
        bonus_position: 10,
        bonus: 1.0,
        steps: &[
            Flag(5, 15.0),
            Excess(20, 0.21),
            Excess(34, 0.22),
            Excess(35, 0.23),
            Excess(33, 0.23),
            Excess(25, 0.15),
            Excess(38, 0.21),
            Excess(17, 0.1),
            Excess(36, 0.15),
            Excess(21, 0.12),
            Excess(22, 0.1),
            Excess(23, 0.15),
            Excess(24, 0.1),
            Excess(37, 0.1),
        ],
    },
    // position 11, class 30
    Class {
        bonus_position: 11,
        bonus: 1.0,
        steps: &[
            Flag(6, 15.0),
            Excess(20, 0.21),
            Excess(34, 0.22),
            Excess(35, 0.23),
            Excess(33, 0.23),
            Excess(25, 0.15),
            Excess(38, 0.21),
            Excess(17, 0.1),
            Excess(36, 0.15),
            Excess(21, 0.12),
            Excess(22, 0.1),
            Excess(23, 0.15),
            Excess(24, 0.1),
            Excess(37, 0.1),
        ],
    },
    // position 12, class 33
    Class {
        bonus_position: 12,
        bonus: 1.0,
        steps: &[
            Flag(4, 1e+01),
            Excess(21, 0.18),
            Excess(22, 0.17),
            Excess(28, 0.19),
            Excess(25, 0.27),
            Excess(38, 0.2),
            Excess(20, 0.21),
            Excess(34, 0.14),
            Excess(33, 0.24),
            Excess(32, 0.1),
            Excess(35, 0.2),
            Excess(36, 0.1),
            Excess(17, 0.13),
        ],
    },
    // position 13, class 38
    Class {
        bonus_position: 13,
        bonus: 1.0,
        steps: &[
            Flag(3, 1e+01),
            Excess(17, 0.2),
            Excess(21, 0.12),
            Excess(22, 0.11),
            Excess(38, 0.27),
            Excess(25, 0.22),
            Excess(28, 0.13),
            Excess(39, 0.15),
            Excess(19, 0.15),
            Excess(35, 0.2),
            Excess(36, 0.32),
            Excess(20, 0.16),
            Excess(34, 0.1),
        ],
    },
];

fn field(block: &[u8; BLOCK_LEN], id: u8) -> u32 {
    let Some(spec) = FIELDS.iter().find(|f| f.id == id) else {
        return 0;
    };
    let mut raw = [0u8; 4];
    raw[..spec.bytes].copy_from_slice(&block[spec.offset..spec.offset + spec.bytes]);
    ((u32::from_le_bytes(raw) >> spec.shift) & spec.mask).min(spec.cap)
}

/// PES 2013's goalkeeper block. READ in its dump (0xce91ea onward, class 0 of
/// the function behind 0xcebb10): the same bonus and flag, then seven terms
/// where PES 2012's has four, with other weights. The other thirteen blocks
/// give the same rating as PES 2012's on every record of the install and on
/// 60,000 random blocks (the client's code run in an emulator), so they are
/// shared.
const GOALKEEPER_2013: Class = Class {
    bonus_position: 0,
    bonus: 1e+01,
    steps: &[
        Flag(16, 3e+01),
        Excess(36, 0.2),
        Excess(32, 0.32),
        Excess(31, 0.4),
        Excess(33, 0.1),
        Excess(18, 0.13),
        Excess(37, 0.27),
    ],
};

/// The rating PES 2012 shows for the player whose record's bytes from +0x78
/// are `block`, rated at its registered position.
pub fn overall(block: &[u8; BLOCK_LEN]) -> i64 {
    rate(block, &CLASSES[0])
}

/// The rating PES 2013 shows for the same bytes.
pub fn overall_2013(block: &[u8; BLOCK_LEN]) -> i64 {
    rate(block, &GOALKEEPER_2013)
}

fn rate(block: &[u8; BLOCK_LEN], goalkeeper: &Class) -> i64 {
    let position = field(block, POSITION);
    // 14 reads the table's own entry, which is class 0 (a goalkeeper's); the
    // wrapper sends 15 and above to 13, which the getter's cap rules out.
    let class = match position {
        0 | 14 => goalkeeper,
        p => &CLASSES[p as usize],
    };
    let mut sum = if position == class.bonus_position {
        class.bonus
    } else {
        0.0
    };
    for step in class.steps {
        let term = match *step {
            Flag(id, w) => f64::from(field(block, id)) * f64::from(w),
            Excess(id, w) => f64::from(field(block, id).saturating_sub(50)) * f64::from(w),
        };
        sum = (f64::from(sum) + term) as f32;
    }
    (f64::from(sum.clamp(1.0, 109.0)) + 0.5) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> [u8; BLOCK_LEN] {
        let mut out = [0u8; BLOCK_LEN];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).expect("hex");
        }
        out
    }

    #[test]
    fn matches_what_the_executable_returned_on_synthetic_blocks() {
        let cases: &[(&str, i64)] = &[
        ("3102ba63a8059ea7f2368dd46aff9654d09bba950068db0f10d658b8c267b54ad4fc398347d9a5e14bd2b31b", 61),
        ("e80d804e43e3234cf0f602431f38aa024a06113cd1380a7ab57fd0729b8d480ca1cf22cc193f960c410089dd", 93),
        ("2e01e08eed1c7340cc44ce5e5fc4e6607ecb52f204db5ed55eb569b1e87594ace6f62d62201d9d42b9684208", 63),
        ("5e1067d0b24b0cef7e160afc1d32570cfa045d19101b638dbe16f49383edf645feca98fd897078b10a2f0b7b", 60),
        ("201ba6c21c7135a08c162c81eec9ebacca2880fa9fe0bd1bff62bf110e5fa4dcc066a81bd8631176417baa92", 55),
        ("c011106b60c96cf9e1d1c43590d2d0b286ba5910426696f0cebf498e64a74e7af48af263870152e6bc3c2665", 69),
        ("ac2f6410d57d9548b446f94589b2493a6e376712f681f8aa3102e8326e40bd919faf2b6a8da73eb1f018dfa7", 70),
        ("992d12cef2ca6f6ea6a2a7378a0c495bea65b67716a801eb2487e681ef9b5667211619b5a4284a2d2d9bee0e", 72),
        ("272de205095317cc5e2dcec7ef6d3d39a8f35fbbc3efd87fd2033826474ef8468e9dee8935053ce64df01618", 33),
        ("ca377906f24c0c55143ead71a416c4682e09fe916492cf66def62205ada8ee3834e674a616ca4d07a0a6f367", 50),
        ("523908cea8aa93d414535a268ef9d6e8bdca5eb0407b689dc8950bc045f2fca80780001379c7d5725963e90e", 60),
        ("66395657ab20ab233c8716b6f65de8f3aa420e633e3317b869a3b145466021f9fdffa9a197c17535d36beaff", 57),
        ("944bb819567a5ff2bb44e7c1f85e7cb6410ecd12c81de28a715cc26212f71a9961318776da720bb5cfdf202c", 62),
        ("da4b6e74421a44df0f8f861dc5e8965a163d2d3e78d8148665f4b93bf53ed959a4ed0ef023c0995ed12243af", 34),
        ("ca43a10625511823ad06eff1cea3826fc297ff615b2d324f63a673d2a2db734b3d38661ddadc50a430dd2c68", 63),
        ("6f52d073165a67a263db2fe21243faaa5bbb445201a9e2883ed43c7cab8497508f958e8d056a6706be8f0db4", 57),
        ("595ff90ce4a05730190298a697a04245e6c8a7d8c96783e9f3609ad3382c2c8341f455d56e5923771a2afe9a", 28),
        ("8a5e575f2fd0f15d6e8c05406926abedfcd092a9de5f617f90a7e202bd892dc687a0ad5bbd415573e874d22c", 68),
        ("e8661d240514383a578b5fa36c7ee7d0a9b1d008066826604b97ec62b5f2fe695b36f6946df5c041769eb337", 52),
        ("6b63434f57b096bb78e8adba31ebf90e2a034f115c40e8d3f7a8028d9ed7fce6828788c26a59b1c853778e3c", 44),
        ("e063543ced58a76dbc844f1618415d2927199c4867323fd02d0c95d4ee7f7bccc45780bd8448e40391843cf7", 65),
        ("7b7ba1098bf76ac59f755bcab5375caa597da0cbcd005501284f67f5761a645b1659ae0b608a82e50dea3c9e", 62),
        ("0675ed00d6a53c7b6b54d8f576d4c94183633b876ee1e0ee36821f10d8138c81fa78f4baae42cc71e2336dc6", 63),
        ("f27afd4cb0de77e20bd081b9500f71d4e4295c10887d6e3ffa23e66780bcbde4e80a4f65b3ef73006df6a189", 65),
        ("e3863ead36493b789afb58cb879d00eeb4b299d0c9515c54a0d40da5476d3607ed286182dce77f6651a6e78f", 57),
        ("0a891af21f57410cd4ac07ede0fe154c26f9250bbb7f016a889de58af53e19c624472a8ca3f650833b45bd68", 37),
        ("c98e037b99965681f58b27822f8b348728616ea0b2843d04fdba639c099b67c52de0904857f338cc68e0d79f", 15),
        ("50960ad01b1a39886858a59811dbe3a227eec57b6554981231bbf73c3024c4669076c2aca24d41f5355cccfa", 32),
        ("1392ecc07eb38d975f0121c7b7e7c0df7f9742a522eb3dc86b690a580ef2d297cf4506be64ea9003a33df185", 55),
        ("9e949a4c4c12420ac7054f4a60323ab756d730dee11080d6dd16fbbdbf48fee06b48e4d1e4ec6e4cdd02cc8a", 46),
        ("04aaad8aaa510196192088e2d60f14e4ae7d7606981ffb957baed3db0e3bdd23133c9b6363a7aea831a61c6d", 49),
        ("d5af387eb94282645f2d71e343fced2bfdd5208246fcdd2d4fea923c6229d735427ccb1e4d3cfd7a9a8d9703", 54),
        ("afa801c00d91153de398257e5be537b24a0a47d33d3305bea4b19189ee3835253a19fc21f0020d1394f4e72b", 26),
        ("cabbd7bb22b72bf9220da8c488803c109ef5d29b1fcdee47e3f5eb62dcd0ad496821461afe81e019433aca88", 36),
        ("e5b5ebcbea12c656267505789657f3be86c2e36cf0d043edf870aaaab6d94e73b44d4946190e11a398385b33", 56),
        ("aeba5641082b7bfe53fe0f7ab801b6068caf23d0bbe10fb7868f0f5a0b3ac524f978089837463c8af7871001", 39),
        ("a5c1552245b06b164dd5b4d67704744d50a40ff2295138ecd5b10cec9f40aa1a851da48487cb25c1f0d381d7", 57),
        ("aecbab6378ce55499924276c6248cae04a04e49769b8b1bef25ee59650981c91d98fc73e54a2b94814353f83", 48),
        ("15c7ee51fa4dec4407a6b1c7dc7fed4763326d5d7fc281b22b5707632912dd6d45600f5f47915f3dfc5aabc7", 64),
        ("45da10ee8c7585771f0c4ed44a9095e19d6cd1415fc200953171d9b9f95648be69ab354b2623fa5cd9b2ca31", 37),
        ("6cdaaf57082ae01726d117136c90a89b4612e9b67e4ef117192a5a38bbcd1bdca7ed3031e80efa230bf02a4e", 42),
        ("70d7df581c4abe8a79ceb06a078f9d0dbfbce5ba9e8a3b97d5154b3a089150196c8746dac84c7f3a06a232f1", 39),
        ("27e07f22516a34ae6447b4676a680b638c09d45dc81b09052399a00b7125a39bb3e917787b41b73719289d0d", 27),
        ("d8efc5aa03f6035e678fd7d892aba62cbc248b5e8ef56aac54a9963b5447e08b5bb15aed6c4a3d04c45eac9a", 52),
        ("f2e4f395d6642428de02efced82610092a3ddb0bafcc4f4893a0d9b8d8016ad131d81d63b1dc5312b77b0af2", 56),
        ("56053f505c5459445443624f6050494e3e3f62605d593c5e5747594144443c4a4458555960424e3f4d5c5c51", 41),
        ("e219535d4a6355625f405b414a485848554c526249594e515b5345455a4d3d5753604743624752565e41634b", 69),
        ("d5295860595460514744454d3c493d4f3c5a425d62615e59403e484249584a5b5f524043405f3d5257425c4c", 75),
        ("c83f505a3c445761626145595f604658505e5f4151523c6262595662615f44544e3f49454b516041524e5251", 68),
        ("274558524e4c3e5d593f5d586350433e5a4c454d52515a58634349574d45625e4f3c3f495442474c63404351", 61),
        ("295d40614942485d594a48453c5f603d5e5d4b585e4d3c5745514d4f47455251483d423e5244565a48475058", 57),
        ("216e5b5a4d625962425949625f4d63455b5e3e3f633e635d506240614a4c585f545545635e473f5243624556", 84),
        ("767162615d5e5551595b40514a4b4b503f455c3d584d63544e58594e3c554f464a52636363454c5f5b46494d", 72),
        ("d484435e565b4c49565d5b3e456147554347604d3e46614e445a3e4d574e4f3c4744456343605d515f515d3c", 64),
        ("10955d3f4051575d4c4462613c3c5f5c55505e4c4a3e5d4a5f40445f584f4b3c4c444161504b584651624448", 71),
        ("7ca548445040633d47414a4163595f5c635f41424f4d51434d63534f5547434359404759434f40614859434e", 70),
        ("ffb8604e5d425845604545543e583e584b4b3f484d585e46473d43425f5c4f4e5e445163455c456249464247", 58),
        ("d2cd484d613f54505941434e4b5b5d5f403c4246515d434d555d48533e52554e615d4b5c4f53554a61625747", 54),
        ("b4d952524d4c4a5e3d505b583c3c515e48445d3c413e4440444d545d5c52544d3e575f4e475d523c5b3f615a", 50),
        ("7de0453e44535c624b515f4a4e625761585b59475f4e613e54594e454d5d4f5f50465151525646425d475558", 27),
        ("0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000", 10),
        ("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff", 90),
        ];
        for (hex, want) in cases {
            assert_eq!(overall(&unhex(hex)), *want, "{hex}");
        }
    }

    #[test]
    fn the_position_decides_which_block_rates_the_player() {
        let mut b = [0u8; BLOCK_LEN];
        b[1] = 0; // goalkeeper, nothing else set: the bonus alone
        assert_eq!(overall(&b), 10);
        b[1] = 1 << 4; // position 1 has its own, smaller bonus
        assert_eq!(overall(&b), 5);
        b[1] = 14 << 4; // class 0 again, but not its position: no bonus, clamped up
        assert_eq!(overall(&b), 1);
    }

    /// PES 2013's client run in an emulator (0xcebb10 on the block, the
    /// position from field 2): 24 goalkeepers and one block per other
    /// position, from a fixed seed.
    #[test]
    fn matches_what_pes2013s_executable_returned_on_synthetic_blocks() {
        let cases: &[(&str, i64)] = &[
        ("eb0e1fe18693d4f3c44f4178488469801859b2121f62b53ee54eca7d375c03e96f8741528701830998f02a8c", 44),
        ("c506cb23f3e16b718ad2affee5b0a506a52fd635a6b660dd7d719f74122fe71ffff3fecbe1f0dbcdaf1343be", 85),
        ("810c12293a12acb0a4c6ee6d59af82f61412ac7ec79550c9822a35659f33bb59fdf175a244d17dc4954b4d3a", 33),
        ("39002205a1ada488c0e61f06a0c444be2c2f40d75d4c5efc5f3b3d4d7c5679834c6aae0293d8694a61f03e3f", 30),
        ("58058f1dae27bfc701a975e0193b0eb036ccaa8b74305d0ba7c3a9b97a1ca572a19cd0214be9fef81acd2b9e", 43),
        ("890dcc5839b926b82420866e124dfa8a07bb8c187cc46920a04380118acf4f76cee1300dc71b30204a6d6ac9", 48),
        ("b20bc421f1bcfe6eff618d54bdbd1dd3dcc82e36a190dfd7275bb0aa39aea93eaeecae65f11ec7e8462d4222", 73),
        ("460faab9c29cf7ae02c4db835d5c8f06a50cb1e2870c387e900b6c54a3304fd72b64b6feb310d9f531b58405", 60),
        ("d608c5ae3934fdf743745465ec32c668429656f2b350b6785c8beac89734b9bfbc94ce74608154e6746ead44", 61),
        ("110ef9e97c3fe1055d6f18bafc0a42ad98a3c7002535ae87690270a02bae813c5189a04a662cfba217cb23c3", 78),
        ("cb07e044900bd865380afc84bce64c87d49000890b56afc4acf14738ddda0fc830e3a3df02ea222066201f21", 47),
        ("900e7b2bfc3e1efff8f92ced0c132b43b807e9fb9a540fd9dd430fce6b4862f044fddf0874246d83ff323d02", 55),
        ("f80c8ddf71fe95edc9e29eef5438b6b1ee8352d6edbd80caeb5c5cddb6ac4ec9710825f7ef1d30199f1c7ff7", 98),
        ("6e035190c416f631ba1ff1d94e797addc55a9b5de430d34870d098f5bdce32d1de18697818cf1f60eb7bfa4d", 36),
        ("650175456789f2e5b08212e55507df6d749df4846a838b3c5d4d49ec48311f4b7c02d77f15f1aea03e5c4960", 42),
        ("fb06e527557cfd2ce243c0441bbaae5b63f156dda60bfa26fa15ce5ce82fd2768b73d91121d4ab333a1dea70", 94),
        ("e4051784e3e45b3b61db479c1dd046ca2ccbacb22e6c4c28f1656bab314ef40a9cfdde43d42a814d2d621042", 52),
        ("2c04d30395ceb4109babb278b472c311850d7fa3df4ce218d4f0a4ed8231f00978eca1370ec13c5ecab2d989", 67),
        ("270f50ff669b8d2a59bfbe9a0041acb35315a381872837fa1527584959d3d5f8c91260afe3751e6ed3e94cec", 49),
        ("5c0de2e3f88183630aff5bb0f6890a6ff5cba329ecab31fe67b0eff0e58a1d69a47807d83c8a546e42789c8c", 81),
        ("e90f2eb87fc1e93cb9c8ffc55036ab80a8e5acdd962040d6c233b51cb3ed17ff141732c3a26cf1a4c3cabe9e", 29),
        ("2706e0f34d8528152b569c4d894b9136b252445f9f04b3ceaa726dbff8ed75d41bfb5d23be7e6a21308f9a7f", 61),
        ("f30c0dca7cdcaae097efce028e8dbf12fe1a1b137d5985f397016be39cb9791b3ebb29a9edfabf544d6b7e67", 59),
        ("93025ceff88e0d9b490ff77f9a62669fb146a5526db9de453206be782ccdce52057a07a4c1411227e1450859", 53),
        ("56182f8161ffc0f5dc8f1fb016db7df5a55c1faf356df9637fd32d6e80eeb9ffa1219105a8d23b5cb1a3c6c6", 83),
        ("152dc4f92abbd5b95db8a9b8c91d9d973337b520ea094db1b778ba32359c51aa4c01ddf7538f93f25143d005", 50),
        ("fc3a01c762698fe1417cec3b702fc4241d64cac42894bcf8c2e4c74096596bed07753f52a0ad8a079ba42cdc", 54),
        ("cf4424210716c3e79654a42c950e805471b372a3e93125066c8ee6382b9bfdde6b2dda4a38a035d346604c29", 19),
        ("c052bd26d9865cd2fb45f19225ac19d6ad113b319919c57ff4d770e4e263ad463db0eb4721299670cc2b70eb", 32),
        ("1f6b1dd3227c319a8eec40bf78f18934beb0be5deed8cff9483c52d3e4c92613fa1ec47e5b0c821f608bab75", 68),
        ("e3703c18c0dce821bc0b3d7d73324cec48eeed17f3720e52a5935aaa36909eda7f70da5953b2524e37977bb1", 73),
        ("6d8b53513a2bb7c8a9fe7902ada98be42d36ef5fa725ff8152d8d81a306a336faf1235dfc9e77185248ad4c8", 54),
        ("339d9d4785d481c05bf260ef07df4590626fc41bc19903d73dc81c73ab2f32b1a3cd8ffc3a430683d2119511", 47),
        ("01a791033233f09c893928a2727e06236eb7af0003903ee47e1234f943b329fb60c8f4ce4b3e4162dce152b5", 33),
        ("66b2ad66d6f5ec8834686eaafe03ba705fbee834ed9aa81c8d03e60374231051c9830594ee03d3d713fe4fd3", 80),
        ("a2c7f13364fd7bafbdc83c7e0261887940109380014f3cdfa1b1dfd383802fa7fb761e2f4ad92e8fc0017192", 49),
        ("0ddbb493c1626f710c182ffaac3cbb49458e0f92c0d55683f1b520c1ab989149643a962cf133d72c779cb3bf", 43),
        ];
        for (hex, want) in cases {
            let block = unhex(hex);
            assert_eq!(overall_2013(&block), *want, "{hex}");
        }
        // Only the goalkeeper's block differs from PES 2012's.
        let different = cases
            .iter()
            .filter(|(hex, _)| overall(&unhex(hex)) != overall_2013(&unhex(hex)))
            .count();
        assert!(different > 0);
        for (hex, _) in cases
            .iter()
            .filter(|(hex, _)| field(&unhex(hex), POSITION) != 0)
        {
            assert_eq!(overall(&unhex(hex)), overall_2013(&unhex(hex)), "{hex}");
        }
    }
}
