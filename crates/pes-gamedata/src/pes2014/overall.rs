//! PES 2014's own player rating, the number its Sign Player list prints beside
//! a name.
//!
//! READ in the client (a dump of the running process, Ghidra decompile). The
//! list row's rating is the function at 0xc2e4c0 called with the registered
//! position (position 13 reads it from the record) and mode 2. The record it
//! rates is the in-memory one, which `0xc164b0` fills from a 184-byte
//! `Player.bin` record through a setter (`0xc15b80`, field id and value); the
//! getter (`0xc15380`) hands the same ids back. [`ability`], [`adaptation`] and
//! [`registered_position`] carry the file offsets, shifts and masks that
//! decompile gives for each id (an ability is a 6-bit field plus 0x28).
//!
//! The rating of a record at position P is, in order:
//!
//! 1. the sum, in single precision and stored after each term, of
//!    `(ability - 25 if ability >= 25 else ability) * weight` over the rows of
//!    the table at 0x1c5e5b0 (126 rows of position, ability id, weight;
//!    [`WEIGHTS`], in the file's order) whose position is P;
//! 2. truncated after adding 0.5 (the constant at 0x1aac8c8);
//! 3. plus a bonus when P is the registered position ([`OWN`]) or, otherwise,
//!    when the player's adaptation to P (a 2-bit field, the id per position in
//!    [`ADAPTATION_ID`]) is 2 or more ([`SKILLED`]) or exactly 1 ([`ABLE`]);
//! 4. clamped to 40 through 109 (0x28 and 0x6d).
//!
//! Mode 2 adds nothing further: the mode picks one of five multipliers from
//! 0xc2e723 on and the third is 0.0.
//!
//! OBSERVED, one client with a retail install: the Sign Player list and the
//! squad list printed the rating this module gives for 26 players whose shirt
//! name is unique (registered positions 0 to 8, 11 and 12), for example Xavi
//! 97, Casillas 95 and Duff 84 (the install test in `pes2014`). Positions 9
//! and 10 and the adaptation arms are READ and not yet seen.

/// Bytes of a record the rating reads.
pub const RECORD_READ: usize = 0x2c;

/// `(position, ability id, weight)`, the client's table in its own order.
const WEIGHTS: [(u8, u8, f32); 126] = [
    (0, 17, 0.52),
    (0, 28, 0.52),
    (0, 31, 0.12),
    (0, 34, 0.12),
    (2, 15, 0.06),
    (2, 20, 0.1),
    (2, 19, 0.15),
    (2, 23, 0.15),
    (2, 16, 0.15),
    (2, 25, 0.14),
    (2, 30, 0.15),
    (2, 33, 0.15),
    (2, 31, 0.12),
    (2, 34, 0.12),
    (2, 35, 0.13),
    (3, 15, 0.06),
    (3, 20, 0.1),
    (3, 19, 0.15),
    (3, 23, 0.15),
    (3, 16, 0.15),
    (3, 25, 0.14),
    (3, 30, 0.15),
    (3, 33, 0.15),
    (3, 31, 0.12),
    (3, 34, 0.12),
    (3, 35, 0.13),
    (1, 24, 0.2),
    (1, 16, 0.27),
    (1, 25, 0.27),
    (1, 30, 0.11),
    (1, 31, 0.21),
    (1, 34, 0.21),
    (1, 35, 0.1),
    (6, 15, 0.07),
    (6, 20, 0.16),
    (6, 19, 0.26),
    (6, 22, 0.07),
    (6, 23, 0.13),
    (6, 27, 0.04),
    (6, 30, 0.26),
    (6, 33, 0.23),
    (6, 35, 0.14),
    (7, 15, 0.07),
    (7, 20, 0.16),
    (7, 19, 0.26),
    (7, 22, 0.07),
    (7, 23, 0.13),
    (7, 27, 0.04),
    (7, 30, 0.26),
    (7, 33, 0.23),
    (7, 35, 0.14),
    (5, 15, 0.05),
    (5, 20, 0.25),
    (5, 19, 0.25),
    (5, 22, 0.25),
    (5, 23, 0.22),
    (5, 16, 0.03),
    (5, 30, 0.04),
    (5, 33, 0.06),
    (5, 31, 0.05),
    (5, 35, 0.18),
    (4, 15, 0.07),
    (4, 20, 0.19),
    (4, 19, 0.16),
    (4, 22, 0.19),
    (4, 23, 0.2),
    (4, 27, 0.13),
    (4, 16, 0.07),
    (4, 25, 0.03),
    (4, 30, 0.03),
    (4, 33, 0.03),
    (4, 31, 0.14),
    (4, 34, 0.05),
    (4, 35, 0.15),
    (8, 15, 0.15),
    (8, 20, 0.23),
    (8, 19, 0.23),
    (8, 22, 0.23),
    (8, 23, 0.15),
    (8, 21, 0.18),
    (8, 30, 0.05),
    (8, 33, 0.07),
    (8, 31, 0.05),
    (8, 35, 0.03),
    (9, 15, 0.18),
    (9, 20, 0.22),
    (9, 19, 0.22),
    (9, 22, 0.05),
    (9, 23, 0.1),
    (9, 21, 0.12),
    (9, 32, 0.05),
    (9, 30, 0.16),
    (9, 33, 0.16),
    (9, 31, 0.06),
    (9, 35, 0.06),
    (10, 15, 0.18),
    (10, 20, 0.22),
    (10, 19, 0.22),
    (10, 22, 0.05),
    (10, 23, 0.1),
    (10, 21, 0.12),
    (10, 32, 0.05),
    (10, 30, 0.16),
    (10, 33, 0.16),
    (10, 31, 0.06),
    (10, 35, 0.06),
    (11, 15, 0.16),
    (11, 20, 0.2),
    (11, 19, 0.2),
    (11, 22, 0.1),
    (11, 23, 0.1),
    (11, 21, 0.15),
    (11, 32, 0.06),
    (11, 30, 0.1),
    (11, 33, 0.2),
    (11, 31, 0.07),
    (11, 35, 0.04),
    (12, 15, 0.33),
    (12, 20, 0.25),
    (12, 19, 0.15),
    (12, 21, 0.38),
    (12, 24, 0.03),
    (12, 30, 0.05),
    (12, 33, 0.05),
    (12, 31, 0.1),
    (12, 34, 0.03),
];

/// Bonus when the rated position is the registered one, by position.
const OWN: [u8; 13] = [7, 7, 8, 8, 8, 7, 7, 7, 7, 9, 9, 7, 7];
/// Bonus when the adaptation to the position is 2 or more.
const SKILLED: [u8; 13] = [5, 5, 4, 4, 4, 5, 5, 5, 5, 4, 4, 5, 5];
/// Bonus when the adaptation to the position is exactly 1.
const ABLE: [u8; 13] = [3, 2, 2, 2, 2, 3, 3, 3, 3, 2, 2, 3, 3];
/// The getter id of the adaptation to each position (function 0xc29f90).
const ADAPTATION_ID: [u8; 13] = [13, 10, 11, 12, 6, 7, 8, 9, 5, 3, 4, 2, 1];

fn dword(r: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(r[at..at + 4].try_into().expect("four bytes"))
}

/// The registered position, 0 to 12 (getter id 0: the low nibble of +0x24).
pub fn registered_position(r: &[u8]) -> u8 {
    r[0x24] & 0xf
}

/// One ability of the record (getter ids 15 to 35, as the client's loader
/// cuts them), 40 to 103.
fn ability(r: &[u8], id: u8) -> Option<u32> {
    let dword_field = |at: usize, shift: u32| ((dword(r, at) >> shift) & 0x3f) + 0x28;
    let byte_field = |at: usize| (u32::from(r[at]) & 0x3f) + 0x28;
    Some(match id {
        0xf => byte_field(0x1f),
        0x10 => dword_field(0x10, 6),
        0x11 => dword_field(0x18, 12),
        0x12 => byte_field(0x1c),
        0x13 => dword_field(0x1c, 12),
        0x14 => dword_field(0x10, 12),
        0x15 => dword_field(0x20, 6),
        0x16 => byte_field(0x10),
        0x17 => dword_field(0x20, 12),
        0x18 => dword_field(0x10, 18),
        0x19 => byte_field(0x18),
        0x1a => (dword(r, 4) >> 26) + 0x28,
        0x1b => dword_field(0x18, 18),
        0x1c => dword_field(0x18, 6),
        0x1e => dword_field(0x14, 6),
        0x1f => byte_field(0x20),
        0x20 => dword_field(0x1c, 18),
        0x21 => dword_field(0x1c, 6),
        0x22 => byte_field(0x14),
        0x23 => byte_field(0x1b),
        _ => return None,
    })
}

/// The adaptation to a position, 0 to 3 (getter ids 1 to 13).
fn adaptation(r: &[u8], id: u8) -> u32 {
    let (at, shift) = match id {
        1 => (0x24, 0x17),
        2 => (0x28, 2),
        3 => (0x24, 0x19),
        4 => (0x24, 0x1d),
        5 => (0x24, 0xf),
        6 => (0x14, 0x1e),
        7 => (0x18, 0x1e),
        8 => (0x24, 0x13),
        9 => (0x24, 0xd),
        10 => (0x24, 0x15),
        11 => (0x24, 0x11),
        12 => (0x28, 0),
        _ => (0xc, 0x1e),
    };
    (dword(r, at) >> shift) & 3
}

/// The rating of a record at `position`; 40 for a position the table has no
/// rows for (13 and up), as the client's sum is empty there.
pub fn overall_at(record: &[u8], position: u8) -> Option<i64> {
    if record.len() < RECORD_READ {
        return None;
    }
    let mut sum = 0f32;
    for &(p, id, weight) in &WEIGHTS {
        if p == position {
            let mut v = ability(record, id).unwrap_or(0);
            if v >= 0x19 {
                v -= 0x19;
            }
            sum = (f64::from(v) * f64::from(weight) + f64::from(sum)) as f32;
        }
    }
    let mut rating = (f64::from(sum) + 0.5) as u32 as u8;
    if let Some(&own) = OWN.get(usize::from(position)) {
        let at = usize::from(position);
        if registered_position(record) == position {
            rating = rating.wrapping_add(own);
        } else {
            match adaptation(record, ADAPTATION_ID[at]) {
                0 => {}
                1 => rating = rating.wrapping_add(ABLE[at]),
                _ => rating = rating.wrapping_add(SKILLED[at]),
            }
        }
    }
    Some(i64::from(rating.clamp(0x28, 0x6d)))
}

/// The rating of a 184-byte `Player.bin` record at its registered position,
/// which is the number the Sign Player list shows.
pub fn overall(record: &[u8]) -> Option<i64> {
    if record.len() < RECORD_READ {
        return None;
    }
    overall_at(record, registered_position(record))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(position: u8, fill: u8) -> [u8; 184] {
        let mut r = [fill; 184];
        r[0x24] = (r[0x24] & 0xf0) | position;
        r
    }

    #[test]
    fn the_table_holds_the_clients_126_rows_and_positions_0_to_12() {
        assert_eq!(WEIGHTS.len(), 126);
        assert!(WEIGHTS.iter().all(|r| r.0 <= 12));
        assert!((0..=12).all(|p| WEIGHTS.iter().any(|r| r.0 == p)));
    }

    #[test]
    fn a_blank_goalkeeper_floors_and_a_maxed_one_is_107() {
        // 15 * (0.52 + 0.52 + 0.12 + 0.12) + 0.5 truncates to 19, plus 7.
        assert_eq!(overall(&record(0, 0)), Some(40));
        // 78 * 1.28 = 99.84, plus 0.5 truncates to 100, plus 7.
        assert_eq!(overall(&record(0, 0xff)), Some(107));
    }

    #[test]
    fn the_ceiling_is_109_and_a_position_the_table_lacks_floors_at_40() {
        assert_eq!(overall(&record(12, 0xff)), Some(109));
        assert_eq!(overall(&record(14, 0xff)), Some(40));
        assert_eq!(overall(&[0; 10]), None);
    }

    #[test]
    fn another_position_gets_the_adaptation_bonus_and_not_the_own_one() {
        let mut r = record(5, 0xff);
        // Adaptation to position 0 is getter id 13: the top two bits of +0xc.
        let at = |r: &mut [u8; 184], v: u32| {
            let w =
                (u32::from_le_bytes(r[0xc..0x10].try_into().unwrap()) & 0x3fff_ffff) | (v << 30);
            r[0xc..0x10].copy_from_slice(&w.to_le_bytes());
        };
        at(&mut r, 0);
        let none = overall_at(&r, 0).unwrap();
        at(&mut r, 1);
        assert_eq!(overall_at(&r, 0).unwrap(), none + 3);
        at(&mut r, 2);
        assert_eq!(overall_at(&r, 0).unwrap(), none + 5);
        at(&mut r, 3);
        assert_eq!(overall_at(&r, 0).unwrap(), none + 5);
    }
}
