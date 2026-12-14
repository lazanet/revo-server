//! PES 2021's GP achievements: the bits the client sets itself, and the GP
//! each one pays.
//!
//! # What was read
//!
//! From `PES2021.exe` (decompiles of the addresses below; `GPAchievementManager`
//! is the object at `0x14370b328`):
//!
//! - The GP a bit pays is the client's own table: `0x141e63ea0` returns the
//!   first `u32` of the 8-byte entry at `0x142b52c00 + 8 * bit` for a bit below
//!   `0x1ca`, and 0 otherwise. [`GP_PER_BIT`] is that column, copied out of the
//!   file on disk.
//! - The client decides when a bit is earned (`0x140ff8b00`): only for a bit it
//!   does not already hold whose table entry is above 0. It then shows its own
//!   "GP: Acquired %d points!!" toast at once (`0x140ff8ac0`) and queues the
//!   bit. The manager's next pass (`0x140ff8530`) sends the queued bits as
//!   `new_achievement_bit_array` in `CMD_SET_GP_ACHIEVEMENT`, and from the reply
//!   takes `all_achievement_bit_array` as the bits held and `all_gp` into
//!   `+0x94`, the GP every myClub header prints. So the toast is the client's
//!   and the balance is the server's: a reply that does not add the bit's GP
//!   to `all_gp` shows the toast and leaves the header where it was.
//!
//! # What is CHOSEN
//!
//! A bit pays once, the first time it is set in the player's held words, and
//! the amount is [`GP_PER_BIT`]'s, so the most any player can collect is the
//! table's sum. Nothing checks that the player did what a bit stands for; the
//! client is the only side that knows.

/// GP per achievement bit, by bit index (module note).
pub const GP_PER_BIT: [u32; 0x1ca] = [
    240, 600, 1200, 600, 600, 800, 600, 600, 600, 600, 600, 600, 600, 600, 600, 600, 600, 600, 600,
    600, 600, 600, 0, 600, 600, 600, 400, 600, 600, 600, 400, 600, 600, 400, 400, 600, 600, 600,
    600, 400, 400, 600, 600, 600, 600, 600, 600, 600, 400, 400, 400, 400, 600, 600, 600, 600, 600,
    600, 400, 400, 400, 600, 600, 600, 600, 600, 240, 240, 400, 600, 240, 240, 400, 240, 240, 240,
    240, 400, 240, 240, 400, 400, 400, 400, 400, 400, 400, 400, 400, 400, 400, 400, 400, 400, 400,
    400, 400, 1200, 1200, 400, 400, 400, 400, 400, 400, 400, 400, 400, 400, 400, 400, 400, 400,
    400, 400, 600, 600, 400, 800, 800, 800, 800, 800, 800, 800, 800, 800, 800, 800, 800, 800, 400,
    600, 600, 600, 600, 600, 4800, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 400, 400, 2000, 6400, 400, 6400, 240, 2000, 600, 240,
    600, 800, 600, 600, 800, 800, 800, 800, 800, 2000, 800, 800, 800, 800, 800, 800, 800, 600, 600,
    600, 800, 9600, 800, 600, 600, 800, 600, 800, 240, 600, 600, 600, 600, 1200, 600, 1200, 4800,
    9600, 1200, 1200, 1200, 1200, 400, 1200, 1200, 1200, 1200, 1200, 800, 3200, 2000, 1200, 800,
    600, 600, 1200, 6400, 600, 3200, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 1200, 2000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 600, 600, 800, 800, 800, 4800, 0, 2000, 600, 1200, 24000, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// The GP `bit` pays, 0 for a bit past the table.
pub fn gp_for(bit: usize) -> i64 {
    GP_PER_BIT.get(bit).copied().map_or(0, i64::from)
}

/// The GP the bits set in `merged` and not in `held` pay.
pub fn payout(held: &[i64], merged: &[i64]) -> i64 {
    merged
        .iter()
        .enumerate()
        .map(|(i, word)| {
            let new = (word & !held.get(i).copied().unwrap_or(0)) & 0xffff_ffff;
            (0..32)
                .filter(|b| new >> b & 1 == 1)
                .map(|b| gp_for(i * 32 + b))
                .sum::<i64>()
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_the_clients() {
        assert_eq!(GP_PER_BIT.iter().filter(|g| **g > 0).count(), 218);
        assert_eq!(
            GP_PER_BIT.iter().map(|g| i64::from(*g)).sum::<i64>(),
            217_760
        );
        assert_eq!(gp_for(0), 240);
        assert_eq!(gp_for(5), 800);
        assert_eq!(gp_for(0x1c9), 0);
        assert_eq!(gp_for(0x1ca), 0);
    }

    #[test]
    fn only_new_bits_pay() {
        // Bits 0 and 5 held; 1 (600) and 5 sent; 33 (400) in the next word.
        let held = [0b10_0001];
        let merged = [0b10_0011, 0b10];
        assert_eq!(payout(&held, &merged), 600 + 400);
        assert_eq!(payout(&merged, &merged), 0);
    }
}
