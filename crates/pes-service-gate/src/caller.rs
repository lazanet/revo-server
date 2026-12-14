//! Who is on the other end of an HTTP request.
//!
//! The TCP side cannot tell PES 2017 from PES 2021. They speak the same
//! framing, and a deployment points both gate hostnames at one address, so by
//! the time a connection arrives the hostname is gone - this is plain HTTP and
//! plain TCP, with no SNI and no name in the stream.
//!
//! The HTTP side can. Every request carries a `User-Agent`, and this engine
//! puts its own generation in it: PES 2017 sends `WinningEleven/16.0`
//! (**observed**, from a retail client fetching its EULA from this server).
//! That is the same "16" that appears throughout the title's own data, and it
//! is one per year of the series.
//!
//! What this does **not** do is guess the rest of the table. Only the
//! generation that has been seen is named; anything else is reported as the
//! number it gave, so the next client that connects teaches us its own rather
//! than being silently folded into a wrong answer.

/// The engine generation an agent string names, if it names one.
///
/// `WinningEleven/16.0` yields 16. A `Valve Steam GameOverlay` agent - which
/// is what fetches the EULA documents when the client opens them in the overlay
/// browser - yields nothing, because it is the overlay talking and not the
/// game.
pub fn engine_generation(user_agent: &str) -> Option<u32> {
    let rest = user_agent.strip_prefix("WinningEleven/")?;
    let major = rest.split(['.', ' ']).next()?;
    major.parse().ok()
}

/// A short name for a generation, for logs and diagnostics.
///
/// Only 16 is named, because only 16 has been observed. Every other generation
/// is rendered as its number rather than guessed at: this project has spent
/// real time on confident wrong answers, and a log line claiming a title it
/// cannot know is one of the cheaper ways to produce another.
pub fn describe(generation: u32) -> String {
    match generation {
        16 => "PES 2017".to_string(),
        other => format!("WinningEleven generation {other}"),
    }
}

/// What a request says about its sender, for one log line.
pub fn describe_request(user_agent: &str, host: &str) -> String {
    let who = match engine_generation(user_agent) {
        Some(generation) => describe(generation),
        None if user_agent.is_empty() => "an unnamed client".to_string(),
        None => format!("a non-game agent ({user_agent})"),
    };
    if host.is_empty() {
        who
    } else {
        format!("{who} via {host}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The agent a retail PES 2017 client sent this server.
    #[test]
    fn the_observed_agent_is_recognised() {
        assert_eq!(engine_generation("WinningEleven/16.0"), Some(16));
        assert_eq!(describe(16), "PES 2017");
    }

    /// A generation nobody has seen is reported, not guessed. When a PES 2021
    /// client finally sends one, this is what puts its number in the log.
    #[test]
    fn an_unseen_generation_is_reported_rather_than_named() {
        assert_eq!(engine_generation("WinningEleven/20.1"), Some(20));
        assert_eq!(describe(20), "WinningEleven generation 20");
    }

    /// The EULA documents are opened in Steam's overlay browser, which is not
    /// the game and must not be mistaken for it.
    #[test]
    fn the_steam_overlay_is_not_a_game_client() {
        assert_eq!(engine_generation("Valve Steam GameOverlay"), None);
        assert!(describe_request("Valve Steam GameOverlay", "").contains("non-game"));
    }

    #[test]
    fn nonsense_does_not_parse_into_a_generation() {
        for agent in ["", "WinningEleven/", "WinningEleven/x", "curl/8.0"] {
            assert_eq!(engine_generation(agent), None, "{agent:?}");
        }
    }

    #[test]
    fn the_host_is_included_when_there_is_one() {
        let line = describe_request("WinningEleven/16.0", "pes17-pc-gate.cs.konami.net");
        assert!(line.contains("PES 2017"));
        assert!(line.contains("pes17-pc-gate.cs.konami.net"));
    }
}
