//! What a client presents to prove who it is.
//!
//! Each generation of the game uses a different scheme, so the frontends here
//! extract a [`Credential`] from a title's login payload and the backend resolves
//! it to an account. Adding a title means adding an extractor, not a backend;
//! adding a forum or an OAuth provider means adding a backend, not an extractor.

use md5::{Digest as _, Md5};
use subtle::ConstantTimeEq;

/// Bytes occupied by the bearer token in a PES5/PES6 login payload.
pub const BEARER_TOKEN_LEN: usize = 16;

/// A PES6/WE2007 CD key, padded with this many bytes before the password goes
/// into [`pes6_login_digest`].
const PES6_CDKEY_PADDED_LEN: usize = 36;

/// The token a PES5/PES6/WE2007 client sends at [`BEARER_TOKEN_RANGE`] of its
/// `0x3003`: `MD5(cd_key padded with NUL to 36 bytes || password)`, encrypted
/// with Blowfish-ECB under [`pes_proto::crypt::BLOWFISH_PES6`].
///
/// Observed: a real PES6 client's login (2026-09-29) decrypts to the MD5 of its
/// CD key and exactly the password typed on its login screen, and the whole
/// payload is encrypted, so the bytes at the token's offset are that MD5's
/// ciphertext. ECB encrypts each 8-byte block alone and the token is
/// block-aligned, so encrypting the MD5 here gives the client's bytes. A
/// digest of `username-password` only matches a client whose player typed
/// that as its password.
///
/// `None` when `cd_key` is longer than the padded field can hold.
pub fn pes6_login_digest(cd_key: &str, password: &str) -> Option<[u8; 16]> {
    let key_bytes = cd_key.as_bytes();
    if key_bytes.len() > PES6_CDKEY_PADDED_LEN {
        return None;
    }
    let mut input = vec![0u8; PES6_CDKEY_PADDED_LEN];
    input[..key_bytes.len()].copy_from_slice(key_bytes);
    input.extend_from_slice(password.as_bytes());
    let mut hasher = Md5::new();
    hasher.update(&input);
    let mut digest: [u8; 16] = hasher.finalize().into();
    pes_proto::crypt::LoginCipher::pes6()
        .ok()?
        .encrypt(&mut digest)
        .ok()?;
    Some(digest)
}

/// The credential a PES 2009 CD key is linked as: `Credential::Serial` of
/// `pes2009:` and the key's letters and digits, upper-cased, without its
/// dashes. The game's own login carries the key that way (OBSERVED: a retail
/// client's decrypted `0x3003` holds its twenty characters with no dashes);
/// the prefix keeps it apart from every other title's serials (chosen).
/// `None` for a key with nothing in it.
pub fn pes2009_key_credential(cd_key: &str) -> Option<Credential> {
    key_credential("pes2009", cd_key)
}

/// PES 2008's login carries its CD key the same way, so the key is the
/// credential its `auth.mode = "registered"` checks. Kept apart from
/// [`pes2009_key_credential`] so the two games' keys never alias.
pub fn pes2008_key_credential(cd_key: &str) -> Option<Credential> {
    key_credential("pes2008", cd_key)
}

fn key_credential(game: &str, cd_key: &str) -> Option<Credential> {
    let key: String = cd_key
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (!key.is_empty()).then(|| Credential::Serial(format!("{game}:{key}")))
}

/// Where the bearer token sits in the login payload.
///
/// Read from the payload as it arrives, not from its decrypted form: the
/// recorded session hex-encodes these ciphertext bytes and looks them up without
/// ever decrypting, which is why the token works as a bearer credential.
pub const BEARER_TOKEN_RANGE: core::ops::Range<usize> = 32..48;

/// A credential a client presented.
#[derive(Clone, PartialEq, Eq)]
pub enum Credential {
    /// PES5, PES6 and WE2007. A 16-byte opaque token compared for equality.
    ///
    /// This is a bearer credential: whoever holds it is the account. There is no
    /// password and no second factor.
    BearerToken(Vec<u8>),

    /// A disc serial or CD key, where a title gates on one.
    Serial(String),

    /// Konami ID, used by the PES 2010-2013 generation.
    ///
    /// The secret arrives already digested by the client, so the server compares
    /// digests rather than verifying a password.
    KonamiId { game_id: String, secret: Vec<u8> },

    /// A Steam authentication ticket, used by the PES 2021 generation.
    ///
    /// Opaque here on purpose. A ticket is only meaningful once Steam has
    /// validated it; see [`crate::provider::TicketValidator`].
    SteamTicket(Vec<u8>),

    /// A panel-issued non-Steam id, as the decimal id the client reports.
    /// Resolves only to an account the panel issued it to, and never creates
    /// one. See [`crate::nonsteam`].
    NonSteam(String),
}

impl Credential {
    /// Short name of the scheme, for logs and metrics.
    pub fn scheme(&self) -> &'static str {
        match self {
            Credential::BearerToken(_) => "bearer",
            Credential::Serial(_) => "serial",
            Credential::KonamiId { .. } => "konami-id",
            Credential::SteamTicket(_) => "steam",
            Credential::NonSteam(_) => "nonsteam",
        }
    }

    /// Compare two credentials without leaking timing.
    ///
    /// Every scheme here is secret-bearing, so a byte-by-byte comparison would let
    /// an attacker recover a token one byte at a time.
    pub fn ct_eq(&self, other: &Credential) -> bool {
        fn eq(a: &[u8], b: &[u8]) -> bool {
            a.len() == b.len() && bool::from(a.ct_eq(b))
        }
        match (self, other) {
            (Credential::BearerToken(a), Credential::BearerToken(b)) => eq(a, b),
            (Credential::Serial(a), Credential::Serial(b)) => eq(a.as_bytes(), b.as_bytes()),
            (
                Credential::KonamiId {
                    game_id: ga,
                    secret: sa,
                },
                Credential::KonamiId {
                    game_id: gb,
                    secret: sb,
                },
            ) => ga == gb && eq(sa, sb),
            (Credential::SteamTicket(a), Credential::SteamTicket(b)) => eq(a, b),
            (Credential::NonSteam(a), Credential::NonSteam(b)) => eq(a.as_bytes(), b.as_bytes()),
            _ => false,
        }
    }
}

/// Never print a credential. The Debug output names the scheme only.
impl core::fmt::Debug for Credential {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Credential::{}(<redacted>)", self.scheme())
    }
}

// --- Frontends -------------------------------------------------------------

/// Extract the bearer token from a PES5/PES6 login payload.
///
/// Takes the payload exactly as received, before any decryption.
pub fn bearer_from_pes6_login(payload: &[u8]) -> Option<Credential> {
    payload
        .get(BEARER_TOKEN_RANGE)
        .map(|b| Credential::BearerToken(b.to_vec()))
}

/// Render a bearer token as the lowercase hex used by account records.
pub fn bearer_hex(token: &[u8]) -> String {
    use core::fmt::Write;
    let mut s = String::with_capacity(token.len() * 2);
    for b in token {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Characters a generated game password can contain: lowercase letters and
/// digits, minus `0`, `1`, `i`, `l`, `o` - **CHOSEN** so a password read off
/// a screen or copied by hand is never ambiguous between a letter and a digit
/// that look alike.
const GAME_PASSWORD_ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";

/// Length of a generated game password. **CHOSEN**: short enough to type into
/// a game's own login screen, and `31^8` (about 2^39) is far more guesses
/// than this project's login rate limits let anyone try.
pub const GAME_PASSWORD_LEN: usize = 8;

/// A fresh game password.
///
/// PES6/WE2007 and PES 2013 both authenticate a player with this instead of
/// the account's own website password, so a game credential that leaks (a
/// screenshot, a support ticket, a CD key shared with a friend) never exposes
/// the password that also guards the account panel. Unlike the website
/// password it is not hashed at rest: the account panel has to show it back
/// to its own owner, which a hash cannot do, and it is not the credential
/// that protects anything web-facing.
pub fn generate_game_password() -> String {
    let alphabet_len = GAME_PASSWORD_ALPHABET.len();
    // The largest multiple of the alphabet's size that fits a byte, so
    // rejecting anything at or past it leaves every symbol equally likely
    // instead of favouring the ones at the low end of 256 % alphabet_len.
    let limit = (256 / alphabet_len) * alphabet_len;
    let mut out = String::with_capacity(GAME_PASSWORD_LEN);
    let mut byte = [0u8; 1];
    while out.len() < GAME_PASSWORD_LEN {
        getrandom::fill(&mut byte).expect("the operating system has a random source");
        if (byte[0] as usize) >= limit {
            continue;
        }
        out.push(GAME_PASSWORD_ALPHABET[byte[0] as usize % alphabet_len] as char);
    }
    out
}

/// Length of a PES 2008 account token: the length of the CD key the client
/// reads from its registry and sends in `0x3003` (OBSERVED), so a token fits
/// the field a key does.
pub const PES2008_TOKEN_LEN: usize = 20;

/// The characters a PES 2008 registration code is written in (READ,
/// `PES2008.exe` image: the 27 bytes at `0xd54888` decoded by `0xc9d860`,
/// which XORs each with the low three bits of a seeded generator). The order
/// matters: lookups use the position in this table.
pub const PES2008_CODE_ALPHABET: &[u8; 27] = b"9X3JELWDPHMAYNUK6RC4FVST257";

/// The generator the client's registration-code check uses (READ,
/// `0x436ad0`/`0x436b20`/`0x436bb0`): a 32-bit LCG (`x * 0x41c64e6d + 0x3039`)
/// feeding a 64-entry table, and a shuffle that swaps element `i` with
/// element `table_value % (i + 1)`.
struct CodeRng {
    state: u32,
    index: usize,
    table: [u32; 64],
}

impl CodeRng {
    fn new(seed: u32) -> Self {
        let mut state = seed;
        let mut table = [0u32; 64];
        for slot in table.iter_mut() {
            state = state.wrapping_mul(0x41c6_4e6d).wrapping_add(0x3039);
            *slot = state % 0xffff_ffff;
        }
        Self {
            state,
            index: 0x3f,
            table,
        }
    }

    fn next(&mut self) -> u32 {
        self.index = (self.table[self.index] & 0x3f) as usize;
        let old = self.table[self.index];
        self.state = self.state.wrapping_mul(0x41c6_4e6d).wrapping_add(0x3039);
        self.table[self.index] = self.state % 0xffff_ffff;
        old
    }

    fn shuffle<T>(seed: u32, items: &mut [T]) {
        let mut rng = Self::new(seed);
        for i in 1..items.len() {
            let j = (rng.next() % (i as u32 + 1)) as usize;
            items.swap(i, j);
        }
    }
}

/// Split a 20-character code into the 16 payload indexes (positions in the
/// code-specific shuffled alphabet) and the four check indexes (positions in
/// [`PES2008_CODE_ALPHABET`]), or `None` when a character is outside it.
fn pes2008_code_parts(code: &[u8]) -> Option<([u8; 16], [u8; 4])> {
    if code.len() != 20 {
        return None;
    }
    let position = |table: &[u8], c: u8| table.iter().position(|a| *a == c);
    let seed = code
        .iter()
        .fold(1u32, |acc, c| acc.wrapping_add(u32::from(*c)));
    let mut order: Vec<usize> = (0..20).collect();
    CodeRng::shuffle(seed, &mut order);
    let mut placed = [0u8; 20];
    for (i, c) in code.iter().enumerate() {
        placed[order[i]] = *c;
    }
    let mut tail = [0u8; 4];
    let mut packed = 0u32;
    for (slot, c) in tail.iter_mut().zip(&placed[16..]) {
        *slot = position(PES2008_CODE_ALPHABET, *c)? as u8;
        packed = packed << 8 | u32::from(*slot);
    }
    let mut alphabet = *PES2008_CODE_ALPHABET;
    CodeRng::shuffle(packed, &mut alphabet);
    let mut payload = [0u8; 16];
    for (slot, c) in payload.iter_mut().zip(&placed[..16]) {
        *slot = position(&alphabet, *c)? as u8;
    }
    Some((payload, tail))
}

fn pes2008_check_indexes(payload: &[u8; 16]) -> [u8; 4] {
    let hash = Md5::digest(payload);
    [0, 1, 2, 3].map(|k| hash[k] % 27)
}

/// Whether the PES 2008 client's own registration-code check (`PES2008.exe`
/// `0xc9d940`, READ; confirmed against a retail key, OBSERVED) passes
/// `code`, with dashes already removed. The steps: the 20 characters are
/// permuted by a shuffle seeded with their byte sum plus one; the last four,
/// looked up in [`PES2008_CODE_ALPHABET`], give four indexes whose
/// big-endian packing seeds a shuffle of the alphabet; the first sixteen,
/// looked up in that shuffled alphabet, give a 16-byte payload that must start
/// with 1, and the first four bytes of its MD5, each modulo 27, must equal the
/// four indexes.
pub fn pes2008_code_accepted(code: &str) -> bool {
    match pes2008_code_parts(code.as_bytes()) {
        Some((payload, tail)) => payload[0] == 1 && pes2008_check_indexes(&payload) == tail,
        None => false,
    }
}

/// A PES 2008 account token: a random code the game's own check accepts, so
/// the panel can write it into a download in place of a CD key (CHOSEN). 20
/// characters, 15 random payload bytes after the fixed leading 1, so about 70
/// bits of entropy. Kept in the clear like the game password, since the panel
/// writes it into each download.
pub fn generate_pes2008_token() -> String {
    loop {
        let mut random = [0u8; 15];
        getrandom::fill(&mut random).expect("the operating system has a random source");
        let mut payload = [1u8; 16];
        // Reject at 243 (27 * 9) so every index is equally likely.
        let mut ok = true;
        for (slot, b) in payload[1..].iter_mut().zip(random) {
            if b >= 243 {
                ok = false;
                break;
            }
            *slot = b % 27;
        }
        if !ok {
            continue;
        }
        let tail = pes2008_check_indexes(&payload);
        let packed = tail.iter().fold(0u32, |acc, t| acc << 8 | u32::from(*t));
        let mut alphabet = *PES2008_CODE_ALPHABET;
        CodeRng::shuffle(packed, &mut alphabet);
        let mut placed = [0u8; 20];
        for (slot, p) in placed.iter_mut().zip(payload) {
            *slot = alphabet[p as usize];
        }
        for (slot, t) in placed[16..].iter_mut().zip(tail) {
            *slot = PES2008_CODE_ALPHABET[t as usize];
        }
        // The client permutes the typed code by a shuffle seeded with its
        // byte sum, which a permutation does not change, so invert it here.
        let seed = placed
            .iter()
            .fold(1u32, |acc, c| acc.wrapping_add(u32::from(*c)));
        let mut order: Vec<usize> = (0..20).collect();
        CodeRng::shuffle(seed, &mut order);
        let code: String = order.iter().map(|at| placed[*at] as char).collect();
        debug_assert!(pes2008_code_accepted(&code));
        return code;
    }
}

/// Length of a PES6 key the panel issues: the length of the code the client
/// reads from its registry.
pub const PES6_KEY_LEN: usize = 20;

/// The first payload byte a PES6 code must decode to (READ, `pes6.exe`
/// `0xb48e00` passes 1 to the check).
const PES6_PAYLOAD_LEAD: u8 = 1;

/// Split a 20-character PES6 code into its 16 payload indexes and four check
/// indexes, exactly as the client's check does (`pes6.exe` `0xb48a40`, READ):
/// the characters are permuted by a shuffle seeded with their byte sum plus
/// the lead byte; the last four, looked up in [`PES2008_CODE_ALPHABET`], form
/// a little-endian `u32` that seeds a shuffle of the alphabet; the first
/// sixteen, looked up in that shuffled alphabet, are the payload.
fn pes6_code_parts(code: &[u8]) -> Option<([u8; 16], [u8; 4])> {
    if code.len() != PES6_KEY_LEN {
        return None;
    }
    let position = |table: &[u8], c: u8| table.iter().position(|a| *a == c);
    let seed = code.iter().fold(u32::from(PES6_PAYLOAD_LEAD), |acc, c| {
        acc.wrapping_add(u32::from(*c))
    });
    let mut order: Vec<usize> = (0..20).collect();
    CodeRng::shuffle(seed, &mut order);
    let mut placed = [0u8; 20];
    for (i, c) in code.iter().enumerate() {
        placed[order[i]] = *c;
    }
    let mut tail = [0u8; 4];
    let mut packed = 0u32;
    for (k, (slot, c)) in tail.iter_mut().zip(&placed[16..]).enumerate() {
        *slot = position(PES2008_CODE_ALPHABET, *c)? as u8;
        packed |= u32::from(*slot) << (8 * k);
    }
    let mut alphabet = *PES2008_CODE_ALPHABET;
    CodeRng::shuffle(packed, &mut alphabet);
    let mut payload = [0u8; 16];
    for (slot, c) in payload.iter_mut().zip(&placed[..16]) {
        *slot = position(&alphabet, *c)? as u8;
    }
    Some((payload, tail))
}

/// The four check indexes a PES6 payload must carry: the first four bytes of
/// its MD5 as a little-endian `u32`, written as four base-27 digits, most
/// significant first.
fn pes6_check_indexes(payload: &[u8; 16]) -> [u8; 4] {
    let hash = Md5::digest(payload);
    let mut x = u32::from_le_bytes([hash[0], hash[1], hash[2], hash[3]]);
    let mut out = [0u8; 4];
    for slot in out.iter_mut().rev() {
        *slot = (x % 27) as u8;
        x /= 27;
    }
    out
}

/// Whether the PES6 client's own registration-code check (`pes6.exe`
/// `0xb48a40`, READ; the Connect button depends on it) passes `code`, with
/// dashes already removed. Same family as [`pes2008_code_accepted`] (same
/// 27-character alphabet, decoded from the 27 bytes at `0xbbbf8c` by the same
/// XOR scheme, and the same generator), with two differences read from the
/// code: the four check characters are packed least significant first, and
/// they must equal the base-27 digits of the first four MD5 bytes of the
/// payload, not four separate remainders. The payload must start with 1.
/// Confirmed against one retail key (OBSERVED: the install's registry value
/// passes, and fails with the packing reversed).
pub fn pes6_code_accepted(code: &str) -> bool {
    match pes6_code_parts(code.as_bytes()) {
        Some((payload, tail)) => {
            payload[0] == PES6_PAYLOAD_LEAD && pes6_check_indexes(&payload) == tail
        }
        None => false,
    }
}

/// A PES6 key the panel issues in place of a CD key (CHOSEN): a random code
/// the game's own check accepts. 20 characters, 15 random payload indexes
/// after the fixed leading 1, so about 70 bits of entropy.
pub fn generate_pes6_key() -> String {
    loop {
        let mut random = [0u8; 15];
        getrandom::fill(&mut random).expect("the operating system has a random source");
        let mut payload = [PES6_PAYLOAD_LEAD; 16];
        // Reject at 243 (27 * 9) so every index is equally likely.
        if random.iter().any(|b| *b >= 243) {
            continue;
        }
        for (slot, b) in payload[1..].iter_mut().zip(random) {
            *slot = b % 27;
        }
        let tail = pes6_check_indexes(&payload);
        let packed = tail
            .iter()
            .enumerate()
            .fold(0u32, |acc, (k, t)| acc | u32::from(*t) << (8 * k));
        let mut alphabet = *PES2008_CODE_ALPHABET;
        CodeRng::shuffle(packed, &mut alphabet);
        let mut placed = [0u8; 20];
        for (slot, p) in placed.iter_mut().zip(payload) {
            *slot = alphabet[p as usize];
        }
        for (slot, t) in placed[16..].iter_mut().zip(tail) {
            *slot = PES2008_CODE_ALPHABET[t as usize];
        }
        // The client permutes the typed code by a shuffle seeded with its
        // byte sum, which a permutation does not change, so invert it here.
        let seed = placed.iter().fold(u32::from(PES6_PAYLOAD_LEAD), |acc, c| {
            acc.wrapping_add(u32::from(*c))
        });
        let mut order: Vec<usize> = (0..20).collect();
        CodeRng::shuffle(seed, &mut order);
        let code: String = order.iter().map(|at| placed[*at] as char).collect();
        debug_assert!(pes6_code_accepted(&code));
        return code;
    }
}

/// Compare a typed game password against the stored one without leaking
/// timing, the same reasoning as [`Credential::ct_eq`]. Not hashed (see
/// [`generate_game_password`]), so this is the comparison that stands in for
/// one.
pub fn verify_game_password(candidate: &str, stored: &str) -> bool {
    let (a, b) = (candidate.as_bytes(), stored.as_bytes());
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

/// The digest a PES 2009 `0x3003` carries at 32..48: `MD5("1" || the sixteen
/// bytes of the server's `0x3002` reply || the Game ID typed for `auth.php`)`.
/// OBSERVED (two retail clients, 2026-11-01, Game IDs `gaalpha` and
/// `gabravo`, a `0x3002` reply of sixteen zero bytes): both packets matched.
/// The leading `"1"` is the string the packet opens with. INFERRED: that
/// the client hashes whatever the server sent, not only zeros.
pub fn pes2009_game_login_digest(challenge: &[u8; 16], game_id: &str) -> [u8; 16] {
    let mut h = Md5::new();
    h.update(b"1");
    h.update(challenge);
    h.update(game_id.as_bytes());
    h.finalize().into()
}

/// A fresh sixteen-byte `0x3002` challenge.
pub fn pes2009_challenge() -> [u8; 16] {
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw).expect("the operating system has a random source");
    raw
}

/// Lower-case hex of the MD5 of `text`, the form PES 2009's client posts a
/// password in (READ: `pes2009.exe` 0xea48e0 runs the typed password through
/// MD5, 0x860330, and hex-encodes the digest before building
/// `&game_id_password=`).
pub fn md5_hex(text: &str) -> String {
    Md5::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether `posted`, a hex MD5 a client sent in place of a password, matches
/// the stored game password: the MD5 of it, or the stored value itself for an
/// account an MD5 login created (see `LoginBackend::login_konami_id_md5`).
/// Case-insensitive in the hex, constant-time in the comparison.
pub fn verify_game_password_md5(posted: &str, stored: &str) -> bool {
    let posted = posted.to_ascii_lowercase();
    verify_game_password(&posted, &md5_hex(stored))
        || verify_game_password(&posted, &stored.to_ascii_lowercase())
}

/// Parse a hex bearer token back into a credential.
pub fn bearer_from_hex(hex: &str) -> Option<Credential> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok())
        .collect::<Option<Vec<u8>>>()
        .map(Credential::BearerToken)
}

/// Extract a Konami ID credential from a decoded key-value login message.
///
/// The PES 2010-2013 generation carries its login as `key=value` text inside a
/// Blowfish-encrypted body; see [`pes_proto::KvMessage`].
pub fn konami_id_from_kv(msg: &pes_proto::KvMessage) -> Option<Credential> {
    let game_id = msg.text("gameid")?.to_string();
    // Absent when the client has no saved credential yet, which is a legitimate
    // first-contact case rather than a malformed message.
    let secret = msg
        .text("gameid_password")
        .unwrap_or_default()
        .as_bytes()
        .to_vec();
    Some(Credential::KonamiId { game_id, secret })
}

/// Extract a serial from a decoded key-value login message.
pub fn serial_from_kv(msg: &pes_proto::KvMessage) -> Option<Credential> {
    msg.text("serial")
        .map(|s| Credential::Serial(s.to_string()))
}

/// Take a Steam ticket from a login payload.
///
/// The ticket is a binary blob whose structure is Steam's business, so it is
/// carried whole. Nothing here interprets it, and nothing should: only Steam can
/// say whether a ticket is genuine.
pub fn steam_ticket(payload: &[u8]) -> Option<Credential> {
    (!payload.is_empty()).then(|| Credential::SteamTicket(payload.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real PES6 client's `0x3003` (observed, 2026-09-29): CD key
    /// `J52FCN5H7366CPXNYHU7`, password `test1234`, and the ciphertext it sent
    /// at the token's offset.
    #[test]
    fn the_digest_is_the_token_a_real_client_sent() {
        let sent = [
            0x75, 0xc0, 0x13, 0xf5, 0xc9, 0x14, 0x49, 0x13, 0xab, 0x16, 0x86, 0xe6, 0xe2, 0xe2,
            0x3b, 0x63,
        ];
        assert_eq!(
            pes6_login_digest("J52FCN5H7366CPXNYHU7", "test1234"),
            Some(sent)
        );
    }

    #[test]
    fn a_cd_key_that_cannot_fit_the_padded_field_is_refused() {
        let too_long = "x".repeat(40);
        assert_eq!(pes6_login_digest(&too_long, "hunter2"), None);
    }

    #[test]
    fn changing_any_input_changes_the_digest() {
        let base = pes6_login_digest("ABCDE12345ABCDE12345", "hunter2").unwrap();
        assert_ne!(
            base,
            pes6_login_digest("ZZCDE12345ABCDE12345", "hunter2").unwrap()
        );
        assert_ne!(
            base,
            pes6_login_digest("ABCDE12345ABCDE12345", "wrong").unwrap()
        );
    }

    #[test]
    fn a_generated_game_password_has_the_right_length_and_alphabet() {
        for _ in 0..200 {
            let password = generate_game_password();
            assert_eq!(password.len(), GAME_PASSWORD_LEN);
            assert!(
                password
                    .bytes()
                    .all(|b| GAME_PASSWORD_ALPHABET.contains(&b)),
                "{password}"
            );
        }
    }

    #[test]
    fn two_generated_game_passwords_are_not_the_same() {
        // Not a proof of randomness, just a guard against a generator that
        // silently returns a constant.
        assert_ne!(generate_game_password(), generate_game_password());
    }

    #[test]
    fn game_password_verification_is_exact() {
        assert!(verify_game_password("abcd2345", "abcd2345"));
        assert!(!verify_game_password("abcd2345", "abcd2346"));
        assert!(
            !verify_game_password("abcd234", "abcd2345"),
            "different length"
        );
    }
}

/// The characters a PES5 registration code is written in (READ, `pes5.exe`
/// `0xafd850`, "Original Season v8" build): 27 upper-case letters and digits,
/// without 0, 1, 8, B, G, I, O, Q and Z.
pub const PES5_CODE_ALPHABET: &[u8; 27] = b"2345679ACDEFHJKLMNPRSTUVWXY";

/// Whether the PES5 client's own check (`pes5.exe` `0x8d0ad0`, READ) passes
/// `code`, already normalised (20 characters, no dashes). The client keeps
/// its Connect button out of reach until it does (`0x4d44d0`), so a key that
/// fails here cannot log in. The steps: every character is in
/// [`PES5_CODE_ALPHABET`]; the last four are digits `d16..d19` that seed a
/// shuffle of the alphabet and of `0..16` (`0x8d0a30`, `0x8d0a80`: for `i`
/// from 1, `seed = seed * 0x41c64e6d + 0x3039`, swap `a[i]` with
/// `a[seed % (i + 1)]`); the first sixteen, looked up in the shuffled
/// alphabet and placed by the shuffled list, are hashed with MD5; and the
/// first four bytes of the hash, as a little-endian `u32` written in base 27,
/// must be `d16..d19`.
pub fn pes5_code_accepted(code: &str) -> bool {
    let bytes = code.as_bytes();
    if bytes.len() != 20 {
        return false;
    }
    let digit = |c: u8| PES5_CODE_ALPHABET.iter().position(|a| *a == c);
    let Some(all) = bytes
        .iter()
        .map(|c| digit(*c))
        .collect::<Option<Vec<usize>>>()
    else {
        return false;
    };
    let tail = &all[16..];
    let seed =
        tail[0] as u32 | (tail[1] as u32) << 8 | (tail[2] as u32) << 16 | (tail[3] as u32) << 24;
    fn shuffle<T: Copy>(items: &[T], mut seed: u32) -> Vec<T> {
        let mut a = items.to_vec();
        for i in 1..a.len() {
            seed = seed.wrapping_mul(0x41c6_4e6d).wrapping_add(0x3039);
            let j = (seed % (i as u32 + 1)) as usize;
            a.swap(i, j);
        }
        a
    }
    let alphabet = shuffle(PES5_CODE_ALPHABET, seed);
    let order: Vec<usize> = shuffle(&(0..16).collect::<Vec<usize>>(), seed);
    let mut payload = [0u8; 16];
    for (i, c) in bytes[..16].iter().enumerate() {
        let Some(at) = alphabet.iter().position(|a| a == c) else {
            return false;
        };
        payload[order[i]] = at as u8;
    }
    let hash = Md5::digest(payload);
    let mut x = u32::from_le_bytes([hash[0], hash[1], hash[2], hash[3]]);
    let mut want = [0usize; 4];
    for slot in want.iter_mut().rev() {
        *slot = (x % 27) as usize;
        x /= 27;
    }
    want == tail
}

#[cfg(test)]
mod pes5_code_tests {
    use super::*;

    #[test]
    fn the_clients_check_takes_a_placeholder_and_refuses_a_changed_one() {
        // The placeholder the project's PES5 harness logs in with
        // (the development log).
        assert!(pes5_code_accepted("99999999999999997C2W"));
        assert!(
            !pes5_code_accepted("99999999999999997C2X"),
            "a checksum character changed"
        );
        assert!(!pes5_code_accepted("99999999999999997C2"), "19 characters");
        assert!(
            !pes5_code_accepted("99999999999999997C21"),
            "1 is not in the alphabet"
        );
    }
}

#[cfg(test)]
mod pes2008_code_tests {
    use super::*;

    #[test]
    fn a_retail_key_is_accepted_and_a_changed_one_is_not() {
        assert!(pes2008_code_accepted("NA9C97ANHSLC46R5JYM9"));
        assert!(!pes2008_code_accepted("NA9C97ANHSLC46R5JYM8"));
        assert!(!pes2008_code_accepted("NA9C97ANHSLC46R5JYM"));
        assert!(!pes2008_code_accepted("NA9C97ANHSLC46R5JYMA0"));
        assert!(!pes2008_code_accepted("NA9C97ANHSLC46R5JYM1"));
    }

    #[test]
    fn generated_tokens_pass_the_check_and_differ() {
        let first = generate_pes2008_token();
        for _ in 0..200 {
            let t = generate_pes2008_token();
            assert_eq!(t.len(), PES2008_TOKEN_LEN);
            assert!(pes2008_code_accepted(&t), "{t}");
        }
        assert_ne!(first, generate_pes2008_token());
    }
}

#[cfg(test)]
mod pes6_code_tests {
    use super::*;

    #[test]
    fn a_synthetic_key_built_outside_this_crate_is_accepted() {
        // Produced by a separate implementation of the client's check
        // (CHOSEN, not a real key); the same implementation accepts the
        // install's retail key, which is not committed.
        assert!(pes6_code_accepted("PERK9NNFEKN47USWPMLN"));
        assert!(!pes6_code_accepted("PERK9NNFEKN47USWPMLM"));
    }

    #[test]
    fn generated_keys_pass_the_check_and_differ() {
        let first = generate_pes6_key();
        for _ in 0..300 {
            let k = generate_pes6_key();
            assert_eq!(k.len(), PES6_KEY_LEN);
            assert!(pes6_code_accepted(&k), "{k}");
        }
        assert_ne!(first, generate_pes6_key());
    }

    #[test]
    fn a_changed_or_malformed_key_is_refused() {
        let key = generate_pes6_key();
        assert!(!pes6_code_accepted(&key[..19]));
        assert!(!pes6_code_accepted(&format!("{key}2")));
        assert!(!pes6_code_accepted("11111111111111111111"));
        let bytes = key.as_bytes();
        // Replacing any one character with another alphabet member breaks
        // the check, except the rare collision that happens to pass.
        let mut refused = 0;
        let mut tried = 0;
        for at in 0..bytes.len() {
            for c in PES2008_CODE_ALPHABET {
                if *c == bytes[at] {
                    continue;
                }
                let mut changed = bytes.to_vec();
                changed[at] = *c;
                tried += 1;
                if !pes6_code_accepted(std::str::from_utf8(&changed).unwrap()) {
                    refused += 1;
                }
            }
        }
        assert!(refused * 100 >= tried * 99, "{refused} of {tried}");
    }

    #[test]
    fn a_pes2008_token_is_not_a_pes6_key() {
        let mut passing = 0;
        for _ in 0..200 {
            if pes6_code_accepted(&generate_pes2008_token()) {
                passing += 1;
            }
        }
        assert!(passing < 5, "{passing}");
    }
}
