//! What a new account's username may be.
//!
//! Checked when an account is created, by the web panel and by PES 2013's
//! auto-registering login alike, and never when one logs in: an account
//! created before these rules existed keeps working under the name it has.

/// Shortest username accepted. **Chosen.**
pub const MIN_LEN: usize = 3;
/// Longest username accepted. **Chosen**: long enough for any handle a player
/// wants, short enough to lay out in the panel and a lobby list.
pub const MAX_LEN: usize = 32;

/// `Err` with a sentence to show the player when `name` cannot be a new
/// account's username.
///
/// ASCII letters, digits, `_`, `-` and `.` only. **Chosen**: the name is typed
/// into game clients whose text entry and fonts predate Unicode support, is
/// matched case-insensitively by SQLite's ASCII-only `LOWER`, and is written
/// into pages and configuration files, and this set is safe in all of them.
pub fn validate(name: &str) -> Result<(), &'static str> {
    if name.len() < MIN_LEN || name.len() > MAX_LEN {
        return Err("a username is 3 to 32 characters long");
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return Err("a username uses only letters, digits, _, - and .");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rules_accept_and_refuse_what_they_say() {
        for ok in ["abc", "Player_1", "a.b-c", &"x".repeat(20), &"x".repeat(32)] {
            assert_eq!(validate(ok), Ok(()), "{ok}");
        }
        for bad in [
            "",
            "ab",
            &"x".repeat(33),
            "has space",
            "a/b",
            "émile",
            "a<b>",
            "a@b.c",
        ] {
            assert!(validate(bad).is_err(), "{bad}");
        }
    }
}
