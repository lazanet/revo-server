//! PES 2011's own player rating, the number its screens print beside a name.
//!
//! READ in the executable (`pes2011.exe`, not packed). The caller that turns
//! a player record into a rating is 0x67e250: it passes the record plus 0x78
//! to 0x1085490, which copies that block's first 0x2c bytes into a local
//! player struct, reads the registered position with field 9 of the field
//! getter (0x108b4b0), and calls 0xc81b50. 0xc81b50 maps the position to a
//! class through the byte table at 0x14390a4 (`0 5 4 3 8 12 15 19 22 26 29 33
//! 38`, indexed by position, a position above 12 reading past the table) and
//! jumps to the rating at 0xc7f1f0. That function dispatches the class to one
//! of twelve straight-line blocks (the class ranges are in each block's
//! `classes`), each a sum in single precision:
//!
//! - a bonus when the player's registered position is the block's own
//!   (field 9),
//! - flag or small-count fields times a weight (`Flag`), and
//! - an ability above 50 times a weight (`Excess`, `max(a - 50, 0)`),
//!
//! accumulated term by term with a rounding to `f32` after each (the code
//! stores the running sum with `fstp dword`), then clamped to 1 through 109
//! and truncated after adding 0.5 (0xc81ab5 onward, constants 109 at 0x143e720
//! and 0x143e728).
//!
//! The field ids are the getter's switch cases. Fields 23 to 48 are the 7-bit
//! ability bytes (the byte at `p + id - 21`, bit 7 a flag the getter masks
//! off), fields 10 to 21 are the player's positions-played flags, fields 61 to
//! 90 are the counted and flag fields the goalkeeper and centre-back blocks
//! also use. `p` is the record from +0x78.
//!
//! OBSERVED by running the executable's own code: the function at 0x67e250,
//! emulated on each of the 7,285 records of a retail install and on 60,000
//! random records, returned this module's value every time. The tests below
//! carry 47 synthetic records with the values that run produced. PES 2012's
//! rating (0xd41460 there, a different weight table with a 14-entry position
//! map) is not this one; it is not implemented here.

/// Bytes of the record the rating reads, from +0x78.
pub const BLOCK_LEN: usize = 44;
/// Offset of that block in a player record.
pub const BLOCK_AT: usize = 0x78;

#[derive(Clone, Copy)]
enum Step {
    /// `weight * field`.
    Flag(u8, f32),
    /// `weight * max(field - 50, 0)`.
    Excess(u8, f32),
}
use Step::{Excess, Flag};

struct Block {
    /// The classes 0xc7f1f0 sends here (READ from its dispatch chain).
    #[allow(dead_code)]
    classes: &'static [u8],
    bonus_position: u32,
    bonus: f32,
    steps: &'static [Step],
}

/// The class a position maps to (0x14390a4), then the block that class runs.
const POSITION_BLOCK: [usize; 13] = [0, 1, 2, 1, 3, 4, 5, 6, 7, 8, 9, 10, 11];

const BLOCKS: [Block; 12] = [
    Block {
        classes: &[0],
        bonus_position: 0,
        bonus: 1e+01,
        steps: &[
            Flag(10, 3e+01),
            Flag(75, 2.5),
            Flag(74, 2.0),
            Excess(25, 0.2),
            Excess(29, 0.35),
            Excess(48, 0.5),
            Excess(30, 0.15),
        ],
    },
    Block {
        classes: &[1, 2, 3, 5, 6, 7],
        bonus_position: 3,
        bonus: 5.0,
        steps: &[
            Flag(12, 2e+01),
            Excess(24, 0.5),
            Excess(25, 0.45),
            Flag(71, 2.0),
            Excess(43, 0.3),
            Flag(73, 2.0),
            Flag(70, 2.0),
            Excess(26, 0.3),
            Excess(27, 0.1),
            Excess(72, 1.4),
        ],
    },
    Block {
        classes: &[4],
        bonus_position: 2,
        bonus: 5.0,
        steps: &[
            Flag(11, 2e+01),
            Excess(24, 0.45),
            Excess(25, 0.46),
            Flag(71, 3.0),
            Excess(43, 0.3),
            Excess(26, 0.3),
            Excess(46, 0.1),
            Excess(27, 0.2),
            Excess(72, 2.0),
            Excess(42, 0.05),
        ],
    },
    Block {
        classes: &[8, 9],
        bonus_position: 4,
        bonus: 5.0,
        steps: &[
            Flag(13, 2e+01),
            Excess(27, 0.27),
            Excess(28, 0.2),
            Excess(31, 0.15),
            Excess(32, 0.27),
            Excess(35, 0.15),
            Excess(36, 0.2),
            Excess(25, 0.15),
            Excess(26, 0.2),
            Excess(23, 0.15),
            Excess(24, 0.26),
        ],
    },
    Block {
        classes: &[10, 11, 12, 13, 14],
        bonus_position: 5,
        bonus: 1.0,
        steps: &[
            Flag(14, 15.0),
            Excess(25, 0.16),
            Excess(26, 0.3),
            Flag(65, 2.0),
            Excess(43, 0.08),
            Excess(35, 0.24),
            Excess(36, 0.24),
            Excess(31, 0.15),
            Excess(32, 0.15),
            Excess(23, 0.14),
            Excess(24, 0.24),
            Excess(33, 0.2),
            Excess(34, 0.2),
        ],
    },
    Block {
        classes: &[15, 16],
        bonus_position: 6,
        bonus: 5.0,
        steps: &[
            Flag(15, 15.0),
            Excess(27, 0.25),
            Excess(28, 0.2),
            Excess(31, 0.2),
            Excess(32, 0.25),
            Excess(35, 0.18),
            Excess(36, 0.18),
            Excess(25, 0.15),
            Excess(26, 0.24),
            Excess(23, 0.2),
            Excess(24, 0.27),
            Excess(33, 0.15),
            Excess(34, 0.1),
        ],
    },
    Block {
        classes: &[17, 18, 19, 20, 21],
        bonus_position: 7,
        bonus: 1.0,
        steps: &[
            Flag(16, 15.0),
            Excess(26, 0.33),
            Excess(33, 0.2),
            Excess(34, 0.14),
            Flag(65, 1.5),
            Excess(35, 0.22),
            Excess(36, 0.14),
            Excess(25, 0.2),
            Excess(23, 0.23),
            Excess(24, 0.2),
            Excess(31, 0.25),
            Excess(32, 0.2),
        ],
    },
    Block {
        classes: &[22, 23],
        bonus_position: 8,
        bonus: 1.0,
        steps: &[
            Flag(17, 15.0),
            Excess(33, 0.1),
            Excess(34, 0.1),
            Excess(35, 0.14),
            Excess(36, 0.1),
            Excess(31, 0.28),
            Excess(32, 0.3),
            Excess(28, 0.23),
            Excess(27, 0.28),
            Excess(23, 0.18),
            Excess(25, 0.14),
            Excess(26, 0.18),
        ],
    },
    Block {
        classes: &[24, 25, 26, 27, 28],
        bonus_position: 9,
        bonus: 1.0,
        steps: &[
            Flag(18, 1e+01),
            Excess(33, 0.3),
            Excess(34, 0.3),
            Flag(61, 2.0),
            Excess(45, 0.3),
            Flag(62, 2.0),
            Excess(23, 0.2),
            Excess(25, 0.15),
            Excess(27, 0.18),
            Excess(31, 0.22),
            Excess(32, 0.18),
            Excess(26, 0.2),
        ],
    },
    Block {
        classes: &[29, 30],
        bonus_position: 10,
        bonus: 1.0,
        steps: &[
            Flag(19, 15.0),
            Excess(31, 0.2),
            Excess(32, 0.23),
            Excess(30, 0.07),
            Excess(27, 0.24),
            Excess(28, 0.3),
            Excess(23, 0.14),
            Excess(25, 0.22),
            Excess(33, 0.22),
            Excess(34, 0.1),
            Excess(35, 0.12),
            Excess(36, 0.1),
            Excess(90, 3.0),
            Excess(26, 0.14),
        ],
    },
    Block {
        classes: &[31, 32, 33, 34, 35],
        bonus_position: 11,
        bonus: 1.0,
        steps: &[
            Flag(20, 1e+01),
            Excess(33, 0.27),
            Excess(34, 0.18),
            Excess(45, 0.22),
            Excess(37, 0.25),
            Excess(39, 0.15),
            Excess(31, 0.27),
            Excess(32, 0.14),
            Excess(28, 0.21),
            Excess(27, 0.2),
            Excess(25, 0.1),
            Excess(23, 0.15),
        ],
    },
    Block {
        classes: &[36, 37, 38, 39],
        bonus_position: 12,
        bonus: 1.0,
        steps: &[
            Flag(21, 1e+01),
            Excess(23, 0.22),
            Excess(38, 0.27),
            Excess(37, 0.29),
            Excess(39, 0.28),
            Excess(43, 0.15),
            Excess(42, 0.15),
            Excess(27, 0.2),
            Excess(25, 0.25),
            Excess(31, 0.15),
            Excess(32, 0.15),
            Flag(63, 2.0),
        ],
    },
];

/// One field of the getter at 0x108b4b0 (only the ids the blocks read).
fn field(p: &[u8; BLOCK_LEN], id: u8) -> u32 {
    let mut w = [0u32; 11];
    for (i, c) in p.as_chunks::<4>().0.iter().enumerate() {
        w[i] = u32::from_le_bytes(*c);
    }
    match id {
        9 => (w[0] >> 12) & 15,
        10 => (w[0] >> 23) & 1,
        11 => w[0] >> 31,
        12 => (w[1] >> 7) & 1,
        13 => (w[1] >> 15) & 1,
        14 => (w[1] >> 23) & 1,
        15 => w[1] >> 31,
        16 => (w[2] >> 7) & 1,
        17 => (w[2] >> 15) & 1,
        18 => (w[2] >> 23) & 1,
        19 => w[2] >> 31,
        20 => (w[3] >> 7) & 1,
        21 => (w[3] >> 15) & 1,
        23 => u32::from(p[2]) & 127,
        24 => u32::from(p[3]) & 127,
        25 => w[1] & 127,
        26 => (w[1] >> 8) & 127,
        27 => u32::from(p[6]) & 127,
        28 => u32::from(p[7]) & 127,
        29 => w[2] & 127,
        30 => (w[2] >> 8) & 127,
        31 => u32::from(p[10]) & 127,
        32 => u32::from(p[11]) & 127,
        33 => w[3] & 127,
        34 => (w[3] >> 8) & 127,
        35 => u32::from(p[14]) & 127,
        36 => u32::from(p[15]) & 127,
        37 => w[4] & 127,
        38 => (w[4] >> 8) & 127,
        39 => u32::from(p[18]) & 127,
        42 => (w[5] >> 8) & 127,
        43 => u32::from(p[22]) & 127,
        45 => w[6] & 127,
        46 => (w[6] >> 8) & 127,
        48 => u32::from(p[27]) & 127,
        61 => (w[5] >> 7) & 1,
        62 => (w[5] >> 15) & 1,
        63 => (w[5] >> 23) & 1,
        65 => (w[6] >> 23) & 1,
        70 => (w[7] >> 18) & 1,
        71 => (w[7] >> 19) & 1,
        72 => (w[7] >> 20) & 1,
        73 => (w[7] >> 21) & 1,
        74 => (w[7] >> 22) & 1,
        75 => (w[7] >> 23) & 1,
        90 => u32::from(p[39]) & 1,
        _ => 0,
    }
}

/// The rating PES 2011 shows for the player whose record's bytes from +0x78
/// are `block`, or `None` for a registered position the client's table does
/// not cover (above 12).
pub fn overall(block: &[u8; BLOCK_LEN]) -> Option<i64> {
    let position = field(block, 9);
    let b = &BLOCKS[*POSITION_BLOCK.get(position as usize)?];
    let mut sum = if position == b.bonus_position {
        b.bonus
    } else {
        0.0
    };
    for step in b.steps {
        let term = match *step {
            Flag(id, w) => f64::from(field(block, id)) * f64::from(w),
            Excess(id, w) => f64::from(field(block, id).saturating_sub(50)) * f64::from(w),
        };
        sum = (f64::from(sum) + term) as f32;
    }
    Some((f64::from(sum.clamp(1.0, 109.0)) + 0.5) as i64)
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
    fn matches_what_the_executable_returned_on_synthetic_records() {
        let cases: &[(&str, i64)] = &[
        ("6d05b4335b48c6d04f5a33aec43b31adca5be0d450aacec1c4d1574f7648ab73bde201825045e4da32da5e96", 81),
        ("380d37ce29d9453cc44dddb4c936d03ac728d2adc5d139c2cbe35d2dd3bd3e0f658a20090b7db1308f2b2be1", 20),
        ("fc022ec1aede3a40ac29de53a8b535e3622bc640554142acccd0b4595ad29d07c02afa114f172a9070712bc4", 32),
        ("f218afb037552e28abc55b4733534b344448b456d9304251c0afc142f8b2cdf6d818f96864f10ec24dbf3fec", 22),
        ("691060a93533415eced14c2eaa31354438a859cf3dddbac02c2cadb54660accd82d9bd97c874dc4d379e76ff", 12),
        ("8b1b4dc65d4cb0df403350313b62b65ccfb7d6b4b257504b34d34060072c459f41720574a78f91209ad989f5", 48),
        ("ac2eb757d541b8c2dc614e47bac9b36356ac3036c64bd15ecfcfac391903e8095bc02983a04b72f663635341", 60),
        ("d62c2b2ab33abfc9cc302dbfb0e1443d5256d4c9cd304d2a6329c662a5e4e94448405369dac1197208a9c23f", 22),
        ("ce29d63b3cb02cacc44abf572a6163d7d755b05ae23d3e2d53c661ac24fddca2794c2813f8cc737be4a43811", 23),
        ("fa3d52c040cd28ce2cadad502fb8e0c2563d40e3d7d4cd45c4c55dcae620fb7f2883a3926667b803186afd9f", 39),
        ("7330542fc759cfd262c738e1a83fbbb1534fb44932d8613dd2e3c4c7cb9e75166afc1f7b56d7b4052eceef3a", 67),
        ("3c3758e234e0b540b6cde23c3530b0473e5d61deaa552c395c32af449d2b59a224274f6ecd2ec0cd744155ce", 46),
        ("0541bc555d5d4f44bcacddaab9dfce2a53d5b9cc3ebbd15a4ca9d130091330a0331a1d85be9d6e7e71d811ac", 53),
        ("4848ab50afc42e50ca51d05bbf2c5334b45cc6b8b35528d846ca552a2dd6c63c7f357dc7495a10248d2ffecb", 63),
        ("624bd832c15eda54e136ad42e36156c0b044c534506062a8c04bccd16db762f237703a85bf431b802e714c9d", 52),
        ("6d5b2ed65fdcdbd163d5afb5b761c0adbbcadae33c38e255dea9be48555c93534813bda63b3b7afb1ff57334", 64),
        ("9b55355bdfacc35baab3ca3d53dae23046b1c9e1d6c9dd5354c4e0c7ad3a7746c25bc97c124475ebcfe64507", 70),
        ("595456cbd0b2c9c8dd624bb8bbd2405edfe14fb53bdeb14a49b94c47a069d38663e00b8f588f484ab8e1c6d4", 59),
        ("9f662a4962c14a5bccaf47add4322c63ca45c2e2db634139b746c7b0660d856055fc1a075a6dcf89d1ea2af8", 54),
        ("4562b442cf2963383054d9a92ab4b1b62853babcd6beb7cf472ec7d65f0cfe79cd346586b7fa34519b1ace1b", 36),
        ("ce6643a9c0d0425cc94f32cab55fd0ca5035c9b5de4a4f4ddeb0b6e2835b9e3205d38cb30424c5872f8df4e0", 51),
        ("ae74b4b55934e0aeb06037b0562db840aec35dc2cada5530b441d0535a90669aea14a3508a2701e4cd743aec", 39),
        ("7272afd548d0d83d4853dd345b2c462e29aad8cb4fc8e1cc46b1b43320bd4fe9a45a2bd242a3e7f72db07f5c", 48),
        ("937a2b30d3c52c58ae3c4145c3483ec3b54e3f285054aadeb4b342459dd048eda5a745accb116218bc616c94", 48),
        ("f487283c612d5bdd5560df62d0c1cc4eb448cdbd5bd8b839e2afd7d7e776422ad1eb44182a2f3783c464d7ca", 67),
        ("6f883fd94358b3413556b3acdb3d3bc6aea8e03ed0614f2b36b9d2bb33077554114b3de193a3f3893255deb1", 25),
        ("9a854751b5d42f58c14ca9afcf2ed737b8c4c1c82b58b451c0a82eb81064ab13ea6fbc637f41c3837d98f8ff", 29),
        ("0b995e2e50c4db51ac4bced2d8aa4063b2c0c6b2de474acf4e2b43c7d67a6a6a483e96f78cf04a850b0a6791", 69),
        ("b59fb94b63bad255d7baa9a8d9b74d2ad0b242d8d340ab613c57c12b98d1c88777f02649e7c9b57be563b5a7", 45),
        ("1c98c6b8d8b72ac92ee35bd6e2c5b1dc37ced52f2b4fc245afb55fab792ed2e7bfba44394fbef46dd98f18b8", 47),
        ("dcaf3850cdd342bf5957c95cb0bad63037462f48e1bb5a48cfdebe39feebfaaa76c2be6a5f269f742f7ade99", 42),
        ("d9acb734374851e2b4e053aa50aba8b938c3a9cf2a2eb6cab92c58ad6d74a5300ce212a2b6fe5447e184dbc0", 60),
        ("f7abb5bdbdc757b05ddf2c5b2fc4dbdc4fdd5959b544c3d7b8c05bb1d0f5885f9d0ce87b0a9d827a1540a65a", 39),
        ("ceb15c62b3c3513f4d2e45e0bcad4aad43cc4cc7dc53c5bbdcd9282cc47b774abfee718c2ad94cc2aeb800bf", 58),
        ("18b7543c3a60b136bed256bcbf622fbcd544ccce62e1d362b944c9db132ec64d6baca87ef86999b943419fc3", 55),
        ("f5bb37adbf5d3f293fd3414dc05a34574c3fdb404ab15d4dccb3b3adf24546ef8e5bd3ba10db0ce5f6742384", 53),
        ("b0cf32cc3aa9515d5bc3accd4a3bdaca2d3d2d39d7aee1bc2da9d051e531a3385f110184f63bc70e1b864d8b", 25),
        ("5fcfe249bd58c541be3ddbbd53b0c7c74a5b56acd5cf622ac2d8dc5289f052b6b4666f3896ae2f7d022deec3", 76),
        ("6ac65029c93f55a85bafc26342e231b7d732d040d3b23cb54043c93a8a5d7ee381e1f3765b8331f5725f958a", 61),
        ("0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000", 10),
        ("7f0f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f", 104),
        ("0030000000000000000000000000000000000000000000000000000000000000000000000000000000000000", 5),
        ("7f3f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f", 109),
        ("0070000000000000000000000000000000000000000000000000000000000000000000000000000000000000", 1),
        ("7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f", 109),
        ("00c0000000000000000000000000000000000000000000000000000000000000000000000000000000000000", 1),
        ("7fcf7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f", 109),
        ];
        for (hex, want) in cases {
            assert_eq!(overall(&unhex(hex)), Some(*want), "{hex}");
        }
    }

    #[test]
    fn a_position_beyond_the_table_has_no_rating() {
        let mut b = [0u8; BLOCK_LEN];
        b[1] = 13 << 4;
        assert_eq!(overall(&b), None);
    }
}
