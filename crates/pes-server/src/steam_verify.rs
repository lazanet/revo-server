//! Checking a player's own claim to a SteamID64 against Steam's public
//! profile, so linking one to an account is not just "type any number and
//! it's yours".
//!
//! Steam's XML profile document (`?xml=1`) needs no API key and answers over
//! plain HTTPS `GET`. Fetching it is the one place this project's web panel
//! needs an outbound network client, which is why it is walled off behind
//! [`SteamProfileFetcher`]: every other test in this panel runs with no
//! network at all, and this keeps it that way by running against
//! [`FakeSteamProfileFetcher`] instead.

use std::time::Duration;

/// What a fetch of a Steam profile came back with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SteamProfile {
    /// The profile exists. Both fields are Steam's own free text, untrusted
    /// exactly like any other user-controlled string - a caller renders
    /// them through the same HTML-escaping as everything else on this panel.
    Found {
        persona_name: String,
        summary: String,
    },
    /// `<response><error>...</error></response>`, which Steam serves alike
    /// for an id nobody has and a profile hidden by its owner's privacy
    /// settings.
    NotFound,
}

/// Why a fetch did not produce a [`SteamProfile`].
#[derive(Debug)]
pub enum FetchError {
    /// Could not reach Steam at all within the timeout: no outbound
    /// internet, a DNS failure, or Steam itself unreachable.
    #[allow(dead_code)] // carried for the Debug output a failure is logged with
    Network(String),
    /// Steam answered, but not with a document this parser understands.
    Malformed,
}

/// What resolving a `steamcommunity.com/id/<vanity>` name came back with.
///
/// Separate from [`SteamProfile`] because a vanity lookup answers a question
/// that one does not: which SteamID64 the name belongs to. Steam's own XML
/// document for a vanity URL happens to carry both in one response, which is
/// why this carries the profile fields too rather than making a caller fetch
/// them again by id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VanityLookup {
    Found {
        steamid64: String,
        persona_name: String,
        summary: String,
    },
    /// No such vanity name, or its profile is hidden - Steam serves both
    /// alike, the same as [`SteamProfile::NotFound`].
    NotFound,
}

/// Fetches a Steam profile's public XML document, by SteamID64 or by vanity
/// name.
///
/// A trait so every test against this panel's Steam-linking flow runs
/// against a fake and never touches the network.
pub trait SteamProfileFetcher: Send + Sync {
    fn fetch(&self, steamid64: &str) -> Result<SteamProfile, FetchError>;
    fn resolve_vanity(&self, vanity: &str) -> Result<VanityLookup, FetchError>;
}

/// The real fetcher. `ureq`'s blocking client, run from
/// `tokio::task::spawn_blocking` by the caller (`web::WebApp::route` is
/// synchronous; `main.rs`'s connection task is what actually needs to keep
/// the runtime's worker threads free) rather than from anything in this
/// module, which has no async runtime to hand.
pub struct HttpSteamProfileFetcher {
    timeout: Duration,
}

impl HttpSteamProfileFetcher {
    pub fn new(timeout: Duration) -> Self {
        Self { timeout }
    }
}

/// How long one request to Steam may take, connecting and reading together.
/// **Chosen**: the panel request that triggered it waits on a blocking thread
/// for this long at most, and Steam answers in well under a second when it
/// answers at all.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(5);

impl Default for HttpSteamProfileFetcher {
    fn default() -> Self {
        Self::new(FETCH_TIMEOUT)
    }
}

impl SteamProfileFetcher for HttpSteamProfileFetcher {
    fn fetch(&self, steamid64: &str) -> Result<SteamProfile, FetchError> {
        let url = format!("https://steamcommunity.com/profiles/{steamid64}?xml=1");
        let agent = ureq::AgentBuilder::new().timeout(self.timeout).build();
        let response = agent
            .get(&url)
            .call()
            .map_err(|e| FetchError::Network(e.to_string()))?;
        let body = response
            .into_string()
            .map_err(|e| FetchError::Network(e.to_string()))?;
        parse_profile_xml(&body)
    }

    fn resolve_vanity(&self, vanity: &str) -> Result<VanityLookup, FetchError> {
        let url = format!("https://steamcommunity.com/id/{vanity}?xml=1");
        let agent = ureq::AgentBuilder::new().timeout(self.timeout).build();
        let response = agent
            .get(&url)
            .call()
            .map_err(|e| FetchError::Network(e.to_string()))?;
        let body = response
            .into_string()
            .map_err(|e| FetchError::Network(e.to_string()))?;
        parse_vanity_xml(&body)
    }
}

/// A fetcher that answers from a fixed table, for tests.
#[derive(Default, Clone)]
#[allow(dead_code)] // a test double; only the unit tests construct it
pub struct FakeSteamProfileFetcher {
    profiles: std::collections::HashMap<String, Result<SteamProfile, ()>>,
    vanity: std::collections::HashMap<String, Result<VanityLookup, ()>>,
    /// Requests answered, shared by clones so a test can keep one to read.
    pub requests: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[allow(dead_code)] // builders for the test double above
impl FakeSteamProfileFetcher {
    fn count(&self) {
        self.requests
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn with_profile(mut self, steamid64: &str, profile: SteamProfile) -> Self {
        self.profiles.insert(steamid64.to_string(), Ok(profile));
        self
    }

    /// This id's fetch fails with a network error, as an unreachable Steam
    /// or an offline deployment would produce.
    pub fn with_network_failure(mut self, steamid64: &str) -> Self {
        self.profiles.insert(steamid64.to_string(), Err(()));
        self
    }

    /// This vanity name (case-insensitive, matching Steam's own lookup)
    /// resolves to `steamid64` with the given persona name.
    pub fn with_vanity(mut self, vanity: &str, steamid64: &str, persona_name: &str) -> Self {
        self.vanity.insert(
            vanity.to_ascii_lowercase(),
            Ok(VanityLookup::Found {
                steamid64: steamid64.to_string(),
                persona_name: persona_name.to_string(),
                summary: String::new(),
            }),
        );
        self
    }

    /// This vanity name's resolution fails with a network error.
    pub fn with_vanity_network_failure(mut self, vanity: &str) -> Self {
        self.vanity.insert(vanity.to_ascii_lowercase(), Err(()));
        self
    }
}

impl SteamProfileFetcher for FakeSteamProfileFetcher {
    fn fetch(&self, steamid64: &str) -> Result<SteamProfile, FetchError> {
        self.count();
        match self.profiles.get(steamid64) {
            Some(Ok(profile)) => Ok(profile.clone()),
            Some(Err(())) => Err(FetchError::Network("fake network failure".into())),
            None => Ok(SteamProfile::NotFound),
        }
    }

    fn resolve_vanity(&self, vanity: &str) -> Result<VanityLookup, FetchError> {
        self.count();
        match self.vanity.get(&vanity.to_ascii_lowercase()) {
            Some(Ok(lookup)) => Ok(lookup.clone()),
            Some(Err(())) => Err(FetchError::Network("fake network failure".into())),
            None => Ok(VanityLookup::NotFound),
        }
    }
}

/// Extract what this caller needs out of Steam's profile XML without a full
/// XML dependency: `<steamID64>` as a presence check, the `<steamID>` CDATA
/// persona name, and the `<summary>` CDATA, or `<response><error>` for a
/// profile that does not exist. Every value taken out is untrusted text,
/// handed back exactly as Steam sent it.
fn parse_profile_xml(body: &str) -> Result<SteamProfile, FetchError> {
    if body.contains("<error>") {
        return Ok(SteamProfile::NotFound);
    }
    if !body.contains("<steamID64>") {
        return Err(FetchError::Malformed);
    }
    let persona_name = extract_tag_text(body, "steamID").unwrap_or_default();
    let summary = extract_tag_text(body, "summary").unwrap_or_default();
    Ok(SteamProfile::Found {
        persona_name,
        summary,
    })
}

/// Extract a SteamID64 and profile fields out of `steamcommunity.com/id/<vanity>?xml=1`.
///
/// Steam serves the same document shape for a vanity URL as for a numeric
/// one, with `<steamID64>` added, so this shares [`extract_tag_text`] with
/// [`parse_profile_xml`] rather than a second parser.
fn parse_vanity_xml(body: &str) -> Result<VanityLookup, FetchError> {
    if body.contains("<error>") {
        return Ok(VanityLookup::NotFound);
    }
    let Some(steamid64) = extract_tag_text(body, "steamID64") else {
        return Err(FetchError::Malformed);
    };
    let persona_name = extract_tag_text(body, "steamID").unwrap_or_default();
    let summary = extract_tag_text(body, "summary").unwrap_or_default();
    Ok(VanityLookup::Found {
        steamid64,
        persona_name,
        summary,
    })
}

/// The text of `<tag>...</tag>`, unwrapping a `<![CDATA[ ... ]]>` section when
/// present - Steam's own escaping for every free-text field in this
/// document - and returning the element's raw text otherwise, since not
/// every tag in it is CDATA.
fn extract_tag_text(body: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = body.find(&open)? + open.len();
    let end = start + body[start..].find(&close)?;
    let inner = &body[start..end];
    Some(match inner.strip_prefix("<![CDATA[") {
        Some(rest) => rest.strip_suffix("]]>").unwrap_or(rest).to_string(),
        None => inner.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_fetcher_gives_steam_five_seconds() {
        assert_eq!(
            HttpSteamProfileFetcher::default().timeout,
            Duration::from_secs(5)
        );
    }

    const EXISTS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<profile>
<steamID64>76561198000000042</steamID64>
<steamID><![CDATA[Some Player]]></steamID>
<summary><![CDATA[just here to play]]></summary>
</profile>"#;

    const MISSING: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<response>
<error>The specified profile could not be found.</error>
</response>"#;

    #[test]
    fn a_real_profile_document_parses() {
        assert_eq!(
            parse_profile_xml(EXISTS).unwrap(),
            SteamProfile::Found {
                persona_name: "Some Player".into(),
                summary: "just here to play".into()
            },
        );
    }

    #[test]
    fn a_missing_profile_document_is_not_found() {
        assert_eq!(parse_profile_xml(MISSING).unwrap(), SteamProfile::NotFound);
    }

    #[test]
    fn an_unrecognisable_document_is_malformed_not_a_panic() {
        assert!(matches!(
            parse_profile_xml("<html>not this</html>"),
            Err(FetchError::Malformed)
        ));
    }

    #[test]
    fn a_persona_name_with_markup_in_it_comes_back_as_plain_text() {
        // Untrusted the moment it leaves this parser; the caller escapes it.
        // This only checks that CDATA unwrapping does not itself get fooled
        // by a `]]>`-adjacent angle bracket.
        let xml = EXISTS.replace("Some Player", "<script>alert(1)</script>");
        let profile = parse_profile_xml(&xml).unwrap();
        assert_eq!(
            profile,
            SteamProfile::Found {
                persona_name: "<script>alert(1)</script>".into(),
                summary: "just here to play".into(),
            }
        );
    }

    #[test]
    fn the_fake_fetcher_answers_a_configured_profile() {
        let fetcher = FakeSteamProfileFetcher::default().with_profile(
            "76561198000000042",
            SteamProfile::Found {
                persona_name: "Some Player".into(),
                summary: String::new(),
            },
        );
        assert_eq!(
            fetcher.fetch("76561198000000042").unwrap(),
            SteamProfile::Found {
                persona_name: "Some Player".into(),
                summary: String::new()
            },
        );
    }

    #[test]
    fn the_fake_fetcher_defaults_unconfigured_ids_to_not_found() {
        let fetcher = FakeSteamProfileFetcher::default();
        assert_eq!(
            fetcher.fetch("76561198099999999").unwrap(),
            SteamProfile::NotFound
        );
    }

    #[test]
    fn the_fake_fetcher_can_simulate_a_network_failure() {
        let fetcher = FakeSteamProfileFetcher::default().with_network_failure("76561198000000042");
        assert!(matches!(
            fetcher.fetch("76561198000000042"),
            Err(FetchError::Network(_))
        ));
    }

    // --- Vanity URL resolution ------------------------------------------

    const VANITY_EXISTS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<profile>
<steamID64>76561198000000099</steamID64>
<steamID><![CDATA[Vanity Player]]></steamID>
<summary><![CDATA[hi]]></summary>
</profile>"#;

    #[test]
    fn a_real_vanity_document_parses_with_its_steamid64() {
        assert_eq!(
            parse_vanity_xml(VANITY_EXISTS).unwrap(),
            VanityLookup::Found {
                steamid64: "76561198000000099".into(),
                persona_name: "Vanity Player".into(),
                summary: "hi".into(),
            },
        );
    }

    #[test]
    fn a_missing_vanity_name_is_not_found() {
        assert_eq!(parse_vanity_xml(MISSING).unwrap(), VanityLookup::NotFound);
    }

    #[test]
    fn the_fake_fetcher_resolves_a_configured_vanity_name_case_insensitively() {
        let fetcher = FakeSteamProfileFetcher::default().with_vanity(
            "SomeVanity",
            "76561198000000099",
            "Vanity Player",
        );
        assert_eq!(
            fetcher.resolve_vanity("somevanity").unwrap(),
            VanityLookup::Found {
                steamid64: "76561198000000099".into(),
                persona_name: "Vanity Player".into(),
                summary: String::new(),
            },
        );
    }

    #[test]
    fn the_fake_fetcher_defaults_an_unconfigured_vanity_name_to_not_found() {
        let fetcher = FakeSteamProfileFetcher::default();
        assert_eq!(
            fetcher.resolve_vanity("nobody").unwrap(),
            VanityLookup::NotFound
        );
    }
}
