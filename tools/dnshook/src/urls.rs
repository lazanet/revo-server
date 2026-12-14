//! URL helpers for the TLS hooks.

/// The host of an `https://` URL, or `None` for any other scheme.
pub fn https_host(url: &str) -> Option<&str> {
    let rest = url
        .get(..8)
        .filter(|s| s.eq_ignore_ascii_case("https://"))
        .map(|_| &url[8..])?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    Some(host.split(':').next().unwrap_or(host))
}

/// An `https://` URL rewritten to plain `http://` on the same port.
///
/// A URL with no port meant 443 because it said https, and would mean 80 once
/// it says http, so the port is written out. `None` for a URL that is not
/// https.
pub fn https_to_http(url: &str) -> Option<String> {
    https_host(url)?;
    let rest = &url[8..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let host_part = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let port = if host_part.contains(':') { "" } else { ":443" };
    Some(format!("http://{authority}{port}{tail}"))
}

/// An `http://` or `https://` URL with its host replaced by `map(host)`, port
/// and the rest kept. `None` when the scheme is neither or `map` declines.
pub fn replace_host(url: &str, map: impl Fn(&str) -> Option<String>) -> Option<String> {
    let scheme_len = ["http://", "https://"]
        .iter()
        .find(|p| {
            url.get(..p.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(p))
        })?
        .len();
    let rest = &url[scheme_len..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let (user, hostport) = authority
        .rsplit_once('@')
        .map_or(("", authority), |(u, h)| (&authority[..u.len() + 1], h));
    let (host, port) = hostport
        .split_once(':')
        .map_or((hostport, ""), |(h, _)| (h, &hostport[h.len()..]));
    let new = map(host)?;
    Some(format!("{}{user}{new}{port}{tail}", &url[..scheme_len]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_https_url_becomes_http_on_the_port_it_meant() {
        assert_eq!(
            https_to_http("https://a.example/x?y").as_deref(),
            Some("http://a.example:443/x?y")
        );
        assert_eq!(
            https_to_http("HTTPS://a.example:5001/x").as_deref(),
            Some("http://a.example:5001/x")
        );
        assert_eq!(
            https_to_http("https://a.example").as_deref(),
            Some("http://a.example:443")
        );
        assert_eq!(
            https_to_http("https://u:p@a.example/").as_deref(),
            Some("http://u:p@a.example:443/")
        );
        assert_eq!(https_to_http("http://a.example/"), None);
        assert_eq!(https_host("https://u@A.example:5001/x"), Some("A.example"));
    }

    #[test]
    fn a_url_host_is_replaced_keeping_user_port_and_path() {
        let map = |h: &str| (h == "a.example").then(|| "b.example".to_string());
        assert_eq!(
            replace_host("https://u:p@A.example:5001/x?y", |h| map(&h.to_lowercase())).as_deref(),
            Some("https://u:p@b.example:5001/x?y")
        );
        assert_eq!(
            replace_host("http://a.example", map).as_deref(),
            Some("http://b.example")
        );
        assert_eq!(replace_host("http://c.example/", map), None);
        assert_eq!(replace_host("ftp://a.example/", map), None);
    }
}
