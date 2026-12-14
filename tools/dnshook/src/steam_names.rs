//! Names and slot numbers the Steam identity hook relies on, kept apart from
//! the Windows-only hook so the build host can test them.

/// `GetSteamID`'s index in `ISteamUser`'s method table: after `GetHSteamUser`
/// and `BLoggedOn`.
pub const GET_STEAM_ID: usize = 2;

/// `GetAuthSessionTicket`'s index in `ISteamUser`'s method table. READ from the
/// flat `SteamAPI_ISteamUser_GetAuthSessionTicket` export of PES 2017's 32-bit
/// `steam_api.dll` (`call [eax+0x34]`) and of PES 2018, 2019 and 2021's 64-bit
/// ones (`jmp [rax+0x68]`): slot 13 in both.
pub const GET_AUTH_SESSION_TICKET: usize = 13;

/// `GetEncryptedAppTicket`'s index, READ the same way from the same four DLLs
/// (`[eax+0x54]`, `[rax+0xa8]`): slot 21.
pub const GET_ENCRYPTED_APP_TICKET: usize = 21;

/// `SteamUser` followed by a version number, which is not `SteamUserStats`.
pub fn is_user_interface(name: &[u8]) -> bool {
    name.starts_with(b"SteamUser") && name.get(9).is_some_and(u8::is_ascii_digit)
}

/// The version the flat `SteamUser` accessor serves; see `steam_hooks.rs`.
pub const FLAT_USER_VERSION: &str = "SteamUser017";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_interface_names() {
        assert!(is_user_interface(b"SteamUser017"));
        assert!(is_user_interface(b"SteamUser021"));
        assert!(!is_user_interface(b"SteamUserStats011"));
        assert!(!is_user_interface(b"SteamUser"));
        assert!(!is_user_interface(b"SteamClient016"));
    }

    #[test]
    fn flat_accessor_version_is_a_user_interface() {
        assert!(is_user_interface(FLAT_USER_VERSION.as_bytes()));
        assert_eq!(GET_STEAM_ID, 2);
        assert_eq!(GET_AUTH_SESSION_TICKET * 4, 0x34);
        assert_eq!(GET_AUTH_SESSION_TICKET * 8, 0x68);
        assert_eq!(GET_ENCRYPTED_APP_TICKET * 4, 0x54);
        assert_eq!(GET_ENCRYPTED_APP_TICKET * 8, 0xa8);
    }
}
