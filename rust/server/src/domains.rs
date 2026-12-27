/// Normalize a registered host before a parameterized lookup. Never dial the input.
pub fn normalize(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.chars().count() > 300 || raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let raw = if let Some((scheme, rest)) = raw.split_once("://") {
        if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
            return None;
        }
        rest
    } else {
        raw
    };
    let authority = raw.split(['/', '?', '#']).next()?;
    let (host, port) = authority.split_once(':').unwrap_or((authority, ""));
    if !matches!(port, "" | "80" | "443") || host.contains(['@', '*', '[', ']']) {
        return None;
    }
    let host = idna::domain_to_ascii(host.trim_end_matches('.'))
        .ok()?
        .to_ascii_lowercase();
    if host.len() > 253 || !host.contains('.') || host.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    for label in host.split('.') {
        if !(1..=63).contains(&label.len())
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        {
            return None;
        }
    }
    let tld = host.rsplit('.').next()?;
    if tld.len() < 2
        || !(tld.starts_with("xn--") || tld.bytes().all(|c| c.is_ascii_alphabetic()))
        || matches!(
            tld,
            "localhost"
                | "local"
                | "internal"
                | "lan"
                | "home"
                | "test"
                | "invalid"
                | "onion"
                | "arpa"
        )
    {
        return None;
    }
    Some(host)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(
            normalize(" HTTPS://Example.ORG.:443/a ").as_deref(),
            Some("example.org")
        );
        assert_eq!(normalize("bücher.de").as_deref(), Some("xn--bcher-kva.de"));
        for bad in [
            "127.0.0.1",
            "host.local",
            "*.example.org",
            "https://a@b.org",
            "bad-.org",
            "example.com:22",
            "x..org",
            "x.org# a",
        ] {
            assert!(normalize(bad).is_none(), "{bad}");
        }
    }
}
