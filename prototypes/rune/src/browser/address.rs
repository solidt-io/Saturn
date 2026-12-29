//! Saturn and the system browser receive the same validated URL. Search is
//! exclusive to explicit submissions from the address field or the home page.
use anyhow::{Result, bail, ensure};
use url::{Host, Url};

pub(super) fn web(input: &str) -> Result<Url> {
    ensure!(
        input.len() <= 8192 && !input.contains(['\\', '\n', '\r', '\t']),
        "Invalid web address"
    );
    let url = Url::parse(input)?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none(),
        "Only HTTP and HTTPS addresses without credentials can be opened"
    );
    Ok(url)
}

pub(super) fn local(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(domain)) => {
            let domain = domain.trim_end_matches('.');
            domain == "localhost" || domain.ends_with(".localhost") || domain.ends_with(".local")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => {
            ip.is_loopback()
                || ip.is_unique_local()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|x| x.is_loopback() || x.is_private())
        }
        None => false,
    }
}

pub(super) fn resolve(input: &str, engine: &str) -> Result<String> {
    let input = input.trim();
    ensure!(
        !input.is_empty() && input.len() <= 8192,
        "Enter a shorter address or search"
    );
    if input == "about:blank" {
        return Ok(input.into());
    }
    if input.contains("://")
        || input.to_ascii_lowercase().starts_with("https:")
        || input.to_ascii_lowercase().starts_with("http:")
    {
        return Ok(web(input)?.to_string());
    }
    if !input.contains(char::is_whitespace) {
        if let Ok(url) = web(&format!("https://{input}"))
            && (local(&url) || url.host_str().is_some_and(|h| h.contains(['.', ':'])))
        {
            if local(&url) {
                // Parsing as HTTPS has already normalized away :443. Parse
                // the original address under HTTP to preserve an explicit port.
                return Ok(web(&format!("http://{input}"))?.to_string());
            }
            return Ok(url.to_string());
        }
        if Url::parse(input).is_ok() || input.starts_with('/') || input.contains('@') {
            bail!(
                "Only HTTP and HTTPS addresses can be opened. Open a local HTML file with Static preview."
            )
        }
    }
    let base = match engine {
        "google" => "https://www.google.com/search",
        "kagi" => "https://kagi.com/search",
        "startpage" => "https://www.startpage.com/do/search",
        _ => "https://duckduckgo.com/",
    };
    let mut url = Url::parse(base)?;
    url.query_pairs_mut().append_pair("q", input);
    Ok(url.to_string())
}

/// Handoff metadata never automatically includes a fragment, a query string,
/// credentials or a data URL. The user can also remove all metadata in review.
pub(super) fn public(input: &str) -> String {
    match web(input) {
        Ok(url) => format!("{}{}", url.origin().ascii_serialization(), url.path()),
        Err(_) => "page".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_is_explicit_and_private_hosts_stay_in_saturn() {
        for raw in [
            "127.0.0.1:8080/a",
            "localhost:3020",
            "[::1]:8080",
            "host.local",
            "192.168.3.2",
            "172.31.0.5",
            "dev.localhost:3000",
        ] {
            let target = resolve(raw, "").unwrap();
            assert!(
                target.starts_with("http://") && local(&web(&target).unwrap()),
                "{target}"
            );
        }
        assert_eq!(
            resolve("localhost:443", "").unwrap(),
            "http://localhost:443/"
        );
        for raw in [
            "https://172.32.0.1",
            "https://my-localhost.com",
            "https://127.host.org",
        ] {
            assert!(!local(&web(raw).unwrap()))
        }
        assert_eq!(
            resolve("example.org/a", "").unwrap(),
            "https://example.org/a"
        );
        assert_eq!(
            resolve("a query & å", "kagi").unwrap(),
            "https://kagi.com/search?q=a+query+%26+%C3%A5"
        );
        assert_eq!(
            public("https://example.org/a?private=1#token"),
            "https://example.org/a"
        );
        for raw in [
            "javascript:void(0)",
            "file:///tmp/one",
            "chrome://settings",
            "data:text/plain,b",
            "https://user:pass@example.org",
            "http://a\\@b",
        ] {
            assert!(resolve(raw, "").is_err(), "{raw}");
            assert!(web(raw).is_err());
        }
    }
}

/// Locate the URL under a terminal cell, checking OSC 8 hyperlinks first and
/// falling back to scanning terminal-wrapped lines.
/// Use cell coordinates, since UTF-8 byte ranges and wide cells need not match.
pub(super) fn terminal(
    engine: &dyn crate::terminal::engine::TerminalEngine,
    row: u16,
    col: u16,
) -> Option<String> {
    if let Some(uri) = engine.hyperlink_at(row, col)
        && let Ok(valid) = web(&uri)
    {
        return Some(valid.to_string());
    }
    let (rows, cols) = engine.size();
    let mut first = row;
    let mut last = row;
    while first > 0 && row - first < 64 && engine.row_wrapped(first - 1) {
        first -= 1;
    }
    while last + 1 < rows && last - row < 64 && engine.row_wrapped(last) {
        last += 1;
    }
    let mut word = String::new();
    let mut hit = false;
    'scan: for y in first..=last {
        for x in 0..cols {
            let (text, is_cont) = engine.cell_contents(y, x)?;
            if text.is_empty() && is_cont {
                continue;
            }
            if text.is_empty()
                || text.contains(char::is_whitespace)
                || text.contains(['<', '>', '"', '\'', '\u{60}'])
            {
                if hit {
                    break 'scan;
                }
                word.clear();
                continue;
            }
            if word.len() <= 8192 {
                word.push_str(text);
            }
            hit |= y == row && x == col;
        }
    }
    if !hit {
        return None;
    }
    let mut link = word
        .trim_start_matches(['(', '{', '['])
        .trim_end_matches(['.', ',', ';', ':', '!', '}']);
    if link.ends_with(')') && !link.contains('(') {
        link = &link[..link.len() - 1]
    }
    if link.ends_with(']') && !link.contains('[') {
        link = &link[..link.len() - 1]
    }
    web(link).ok().map(String::from)
}

#[test]
fn terminal_click_handles_wrapping_and_ignores_shell_text() {
    let mut engine = crate::terminal::engine::create_vt100(8, 18);
    engine.feed(b"See (http://127.0.0.1:8000/a). Then run ls");
    assert_eq!(
        terminal(&*engine, 1, 4).as_deref(),
        Some("http://127.0.0.1:8000/a")
    );
    assert_eq!(terminal(&*engine, 0, 1), None);
}
