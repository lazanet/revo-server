//! Hostname rewriting for real TLS.
//!
//! A server entry with `rewrite_suffix = "revo.example.com"` makes the game's
//! HTTP stack connect to a name under a domain the operator owns, so an
//! ordinary certificate for `*.revo.example.com` is valid for it and
//! certificate checking stays on. CHOSEN: one DNS label directly under the
//! suffix, because a wildcard certificate covers exactly one label.
//!
//! The mapping is a function of the original name alone and has no inverse by
//! itself (`a-b.c` and `a.b-c` both give `a-b-c`), so a server recovers the
//! original by mapping each name it knows and looking the label up.
//! Nothing here touches Windows.

/// Longest DNS label.
const MAX_LABEL: usize = 63;
/// Characters of the dashed name kept in the hashed form, leaving room for
/// `-` and 16 hex digits.
const KEEP: usize = MAX_LABEL - 17;

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A suffix as written, normalized: lowercase, no leading or trailing dot.
pub fn normalize_suffix(s: &str) -> Result<String, String> {
    let s = s.trim().trim_matches('.').to_ascii_lowercase();
    let ok = !s.is_empty()
        && s.len() <= 190
        && s.contains('.')
        && s.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= MAX_LABEL
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    if ok {
        Ok(s)
    } else {
        Err(format!(
            "`{s}` is not a domain name with at least two labels"
        ))
    }
}

/// The single label `host` maps to: dots become dashes. A result over 63
/// characters becomes its first 46 characters, `-`, and the 64-bit FNV-1a of
/// the whole original name in 16 hex digits, which is stable across runs and
/// platforms.
pub fn label_for(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let dashed = host.replace('.', "-");
    if dashed.len() <= MAX_LABEL {
        return dashed;
    }
    let head = dashed[..KEEP].trim_end_matches('-');
    format!("{head}-{:016x}", fnv1a(&host))
}

/// The full rewritten name for `host` under `suffix` (already normalized).
pub fn rewrite(host: &str, suffix: &str) -> String {
    format!("{}.{suffix}", label_for(host))
}

/// Whether `host` is already a name under `suffix`.
pub fn is_under(host: &str, suffix: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    h.strip_suffix(suffix)
        .is_some_and(|p| p.ends_with('.') && p.len() > 1)
}

/// Replace a `Host:` line in a block of request headers when its value is a
/// name for which `map` gives a rewrite. Other lines pass through. `None` when
/// nothing changed.
pub fn rewrite_host_header(headers: &str, map: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut changed = false;
    let out: Vec<String> = headers
        .split("\r\n")
        .map(|line| {
            let Some((name, value)) = line.split_once(':') else {
                return line.to_string();
            };
            if !name.trim().eq_ignore_ascii_case("host") {
                return line.to_string();
            }
            let value = value.trim();
            let (h, port) = value
                .rsplit_once(':')
                .filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit()))
                .map_or((value, None), |(h, p)| (h, Some(p)));
            match map(h) {
                Some(new) => {
                    changed = true;
                    match port {
                        Some(p) => format!("{name}: {new}:{p}"),
                        None => format!("{name}: {new}"),
                    }
                }
                None => line.to_string(),
            }
        })
        .collect();
    changed.then(|| out.join("\r\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUFFIX: &str = "revo.example.com";

    #[test]
    fn dots_become_dashes_under_one_label() {
        assert_eq!(
            rewrite("pes13-pc-gate.winning-eleven.net", SUFFIX),
            "pes13-pc-gate-winning-eleven-net.revo.example.com"
        );
        assert_eq!(
            rewrite("PES21-x64-gate.cs.konami.net.", SUFFIX),
            "pes21-x64-gate-cs-konami-net.revo.example.com"
        );
    }

    #[test]
    fn a_long_name_gets_a_stable_hashed_label_of_at_most_63() {
        let host = format!("{}.winning-eleven.net", "a".repeat(60));
        let l = label_for(&host);
        assert!(l.len() <= 63, "{l}");
        assert_eq!(l, label_for(&host));
        assert_ne!(
            l,
            label_for(&format!("{}x.winning-eleven.net", "a".repeat(60)))
        );
        assert!(!l.contains('.'));
        // Pinned so the hash cannot drift between releases.
        assert_eq!(fnv1a("a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn suffixes_are_normalized_and_checked() {
        assert_eq!(normalize_suffix(".Revo.Example.COM.").unwrap(), SUFFIX);
        assert!(normalize_suffix("localhost").is_err());
        assert!(normalize_suffix("a..b").is_err());
        assert!(normalize_suffix("").is_err());
    }

    #[test]
    fn under_means_a_proper_subdomain() {
        assert!(is_under("x.revo.example.com", SUFFIX));
        assert!(!is_under("revo.example.com", SUFFIX));
        assert!(!is_under("xrevo.example.com", SUFFIX));
    }

    #[test]
    fn a_host_header_line_is_rewritten_with_its_port_kept() {
        let map = |h: &str| (h == "a.example").then(|| "a-example.revo.example.com".to_string());
        assert_eq!(
            rewrite_host_header("Accept: */*\r\nHost: a.example:8080\r\nX: y", map).as_deref(),
            Some("Accept: */*\r\nHost: a-example.revo.example.com:8080\r\nX: y")
        );
        assert_eq!(rewrite_host_header("Host: other.example", map), None);
    }
}
