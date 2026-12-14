//! The Steam id FL27 logs in with.
//!
//! FL27 ships its own `steam_api64.dll`, which reads the player's Steam id
//! from `SteamID` in the game folder's `sys.ini` (READ: the DLL imports
//! `GetPrivateProfileStringA` and holds the strings `sys.ini` and `SteamID`).
//! FL27 ships that line as `SteamID=2027`, so every install logs in as Steam
//! id 2027 (OBSERVED, 2026-11-03: two clients each sent `username` `7eb` and
//! `steamid` `2027`). That is outside the Steam id range, so a RevoServer files
//! each login under a hash of the request instead, a different player on every
//! launch, and two installs cannot tell each other apart.
//!
//! The DLL answers that read itself, with the id the resolver hook is
//! configured with, so one setting covers both: `DNSHOOK_STEAM_ID` in the
//! environment (two instances on one machine), then `steam_id` in
//! `pes-dnshook.toml` beside the DLL. Empty in either means not set, as it does
//! for the hook. Without one, an id is generated once per Windows account and
//! kept in the cache folder. Each is a 64-bit id in the
//! individual-account Steam range (top 32 bits `0x01100001`), which is what
//! the server keys PES 2021 players on.

/// The top 32 bits of an individual Steam account's 64-bit id.
pub const STEAM_INDIVIDUAL: u64 = 0x0110_0001;

/// An id usable as a player's: in the individual-account range, with a
/// non-zero account number.
pub fn valid(id: u64) -> bool {
    id >> 32 == STEAM_INDIVIDUAL && id & 0xffff_ffff != 0
}

/// `steam_id` from `pes-dnshook.toml`, as a string or an integer; the file's
/// other keys are the hook's and are ignored here.
pub fn from_config(text: &str) -> Result<Option<u64>, String> {
    let table: toml::Table = text.parse().map_err(|e| format!("pes-dnshook.toml: {e}"))?;
    let value = match table.get("steam_id") {
        None => return Ok(None),
        Some(toml::Value::String(s)) if s.trim().is_empty() => return Ok(None),
        Some(toml::Value::String(s)) => s
            .trim()
            .parse::<u64>()
            .map_err(|_| format!("steam_id `{s}` is not a number"))?,
        Some(toml::Value::Integer(n)) => {
            u64::try_from(*n).map_err(|_| format!("steam_id {n} is negative"))?
        }
        Some(other) => return Err(format!("steam_id is a {}, not a number", other.type_str())),
    };
    if !valid(value) {
        return Err(format!(
            "steam_id {value} is not an individual Steam id (765611...)"
        ));
    }
    Ok(Some(value))
}

/// An id in the individual-account range from `seed`'s low 32 bits (never 0).
pub fn generated(seed: u64) -> u64 {
    let account = (seed ^ (seed >> 32)) as u32;
    (STEAM_INDIVIDUAL << 32) | u64::from(account.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_takes_a_string_or_an_integer_in_the_steam_range() {
        assert_eq!(
            from_config("steam_id = \"76561198000000042\"").unwrap(),
            Some(76561198000000042)
        );
        assert_eq!(
            from_config("steam_id = 76561198000000042").unwrap(),
            Some(76561198000000042)
        );
        assert_eq!(from_config("").unwrap(), None);
        assert_eq!(
            from_config("steam_id = \"\"\nlog = \"x.log\"").unwrap(),
            None
        );
        assert!(
            from_config("steam_id = \"2027\"").is_err(),
            "FL27's own value is refused"
        );
        assert!(from_config("steam_id = true").is_err());
    }

    #[test]
    fn a_generated_id_is_always_a_valid_individual_id() {
        for seed in [0, 1, u64::MAX, 0xdead_beef_0000_0000] {
            assert!(valid(generated(seed)), "{seed:x}");
        }
        assert_eq!(generated(42), generated(42));
    }
}
