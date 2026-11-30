use crate::config::hostname;

/// Where another machine reaches a saturnd listening on host:port: its hostname when it listens on every address.
pub fn reach_url(host: &str, port: u16) -> String {
    let host = match host {
        "0.0.0.0" | "::" => hostname(),
        h if h.contains(':') => format!("[{h}]"),
        h => h.to_string(),
    };
    format!("ws://{host}:{port}")
}

/// A phone cannot reach this address.
pub fn local_only(url: &str) -> bool {
    url.contains("127.0.0.1") || url.contains("localhost") || url.contains("[::1]")
}

/// The link the app's QR scanner and deep link take: saturn://pair?url=…&token=….
pub fn pair_link(url: &str, token: &str) -> String {
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    format!("saturn://pair?url={}&token={}", enc(url), enc(token))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reach_urls_name_the_machine_for_every_address() {
        assert_eq!(reach_url("100.1.2.3", 7317), "ws://100.1.2.3:7317");
        assert_eq!(reach_url("fd7a::1", 1), "ws://[fd7a::1]:1");
        assert_eq!(reach_url("0.0.0.0", 1), format!("ws://{}:1", hostname()));
    }

    #[test]
    fn pair_links_escape_the_token() {
        assert_eq!(
            pair_link("ws://h:1", "a+b/c"),
            "saturn://pair?url=ws%3A%2F%2Fh%3A1&token=a%2Bb%2Fc"
        );
    }
}
