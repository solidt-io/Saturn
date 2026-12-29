//! Only the source conversation may resolve checkout-relative destinations.
//! Percent decoding precedes path validation. Never let a URI parser collapse
//! a server name or a parent component into a superficially valid file path.
use super::*;
use markdown::{Action, action};

const THREAD: &str = "saturn://thread/";

#[derive(Clone, Debug, PartialEq, Eq)]
struct Location {
    path: String,
    line: usize,
    column: usize,
}

fn number(text: &str) -> Option<usize> {
    if text.is_empty() || !text.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    text.parse::<usize>()
        .ok()
        .filter(|v| *v <= i32::MAX as usize)
        .map(|v| v.max(1))
}

fn hash(text: &str) -> Option<(usize, usize)> {
    fn point(text: &str) -> Option<(usize, usize)> {
        let (line, column) = text
            .split_once(['c', 'C'])
            .map_or((text, "1"), |(l, c)| (l, c));
        Some((number(line)?, number(column)?))
    }
    let text = text.strip_prefix(['l', 'L'])?;
    if let Some((from, to)) = text.split_once('-') {
        point(to.strip_prefix(['l', 'L']).unwrap_or(to))?;
        point(from)
    } else {
        point(text)
    }
}

pub(super) fn read_path(summary: &str, cwd: &str) -> Option<String> {
    file(summary, cwd).map(|location| location.path)
}

fn file(href: &str, cwd: &str) -> Option<Location> {
    if href.len() > 4096 || cwd.is_empty() {
        return None;
    }
    let href = if href
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("file://"))
    {
        let path = &href[7..];
        if !path.starts_with('/') || path.starts_with("//") {
            return None;
        }
        path
    } else {
        href
    };
    let (encoded, fragment) = href
        .split_once('#')
        .map_or((href, None), |(p, f)| (p, Some(f)));
    if encoded.match_indices('%').any(|(i, _)| {
        !encoded
            .as_bytes()
            .get(i + 1..i + 3)
            .is_some_and(|p| p.iter().all(u8::is_ascii_hexdigit))
    }) {
        return None;
    }
    let decoded = percent_encoding::percent_decode_str(encoded)
        .decode_utf8()
        .ok()?;
    let (file, line, column) = if let Some((file, suffix)) = decoded.split_once(':') {
        let (line, column) = if let Some((l, c)) = suffix.split_once(':') {
            (number(l)?, number(c)?)
        } else if let Some((l, last)) = suffix.split_once('-') {
            number(last)?;
            (number(l)?, 1)
        } else {
            (number(suffix)?, 1)
        };
        (file, line, column)
    } else {
        let (line, column) = match fragment {
            None => (1, 1),
            Some(f) => hash(f)?,
        };
        (decoded.as_ref(), line, column)
    };
    let path = if file.starts_with('/') {
        file.strip_prefix(cwd.trim_end_matches('/'))?
            .strip_prefix('/')?
    } else {
        file.trim_start_matches("./")
    };
    if path.contains(['\\', ':', '?', '#'])
        || path.chars().any(markdown::unsafe_char)
        || path
            .split('/')
            .any(|p| p.is_empty() || p == ".." || p == ".")
    {
        return None;
    }
    Some(Location {
        path: path.to_owned(),
        line,
        column,
    })
}

fn page(href: &str) -> Option<u64> {
    href.strip_prefix("#page-")?.parse().ok()
}

fn urls(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.match_indices(THREAD).filter_map(|(i, _)| {
        let rest = &text[i + THREAD.len()..];
        let len = rest
            .bytes()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'%' | b'~'))
            .count();
        (len > 0 && len <= 4096).then(|| (i, &text[i..i + THREAD.len() + len]))
    })
}

fn conversation<'a>(s: &'a State, href: &str) -> Option<&'a Session> {
    links::resolve(s, href.strip_prefix(THREAD)?)
}

fn route(
    s: &mut State,
    url: &str,
    origin: Option<&Origin>,
    docs: bool,
    external: bool,
    tx: &mut Tx,
) {
    if markdown::web(url) {
        crate::browser::link(s, url, tx);
    } else if docs && let Some(id) = page(url) {
        crate::pages::open_link(s, id, tx);
    } else if let Some(target) = conversation(s, url).map(|row| row.id.clone()) {
        s.open(&target, tx);
    } else if let Some(origin) = origin.filter(|o| o.valid(s))
        && let Some(location) = file(url, &origin.cwd)
    {
        if external {
            let machine = origin.machine.clone();
            let args = json!({"sessionId":origin.id,"file":location.path,"line":location.line});
            s.request(&origin.machine, "editor.open", args, move |s, reply, tx| {
                s.open_reply(&machine, reply, tx)
            });
            tx.request_poll();
        } else {
            crate::editor::open_location(s, location.path, location.line, location.column, tx);
        }
    }
}

pub(super) fn configure(
    s: &State,
    mut doc: Markdown,
    key: &str,
    reply: bool,
    content: &str,
) -> Markdown {
    let origin = if reply { Origin::new(s) } else { None };
    let docs = key.starts_with("docs-preview-");
    let known = Rc::new(
        urls(content)
            .take(128)
            .filter_map(|(_, link)| {
                conversation(s, link).map(|row| (link.to_owned(), row.title.clone()))
            })
            .collect::<HashMap<_, _>>(),
    );
    if !known.is_empty() {
        let mut titles = known
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect::<Vec<_>>();
        titles.sort();
        let targets = known.clone();
        doc = doc.text_links(titles, move |text| {
            urls(text)
                .filter_map(|(at, href)| {
                    let title = targets.get(href)?;
                    Some(TextLink::new(at..at + href.len(), href).text(title.clone()))
                })
                .collect()
        });
    }
    let cwd = origin.as_ref().map(|o| o.cwd.clone());
    let active = origin.clone();
    doc.link_menu(false)
        .link_targets(move |href| {
            markdown::web(href)
                || docs && page(href).is_some()
                || known.contains_key(href)
                || cwd.as_ref().is_some_and(|cwd| file(href, cwd).is_some())
        })
        .link_help(|href| Some(href.to_owned()))
        .on_link_tx(move |s: &mut State, href, tx| route(s, href, active.as_ref(), docs, false, tx))
        .on_link_secondary(move |s: &mut State, href, at, tx| {
            let open = |external| -> Action {
                let target = origin.clone();
                let url = href.to_owned();
                action(move |s, tx| route(s, &url, target.as_ref(), docs, external, tx))
            };
            let copy = |text: String| action(move |_, tx| tx.copy(&text));
            if let Some(row) = conversation(s, href) {
                let target = links::uri(s, row);
                link_menu(
                    s,
                    at,
                    "Conversation",
                    vec![("Open thread", open(false)), ("Copy thread", copy(target))],
                    tx,
                );
            } else if let Some(o) = origin.as_ref().filter(|o| o.valid(s))
                && let Some(loc) = file(href, &o.cwd)
            {
                let absolute = format!("{}/{}", o.cwd.trim_end_matches('/'), loc.path);
                link_menu(
                    s,
                    at,
                    "File",
                    vec![
                        ("Open in editor", open(false)),
                        ("Open in external editor", open(true)),
                        ("Copy path", copy(absolute)),
                        ("Copy relative path", copy(loc.path)),
                    ],
                    tx,
                );
            } else if markdown::web(href) || docs && page(href).is_some() {
                link_menu(
                    s,
                    at,
                    "Link",
                    vec![("Open link", open(false)), ("Copy link", copy(href.into()))],
                    tx,
                );
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_jumps_decode_paths_and_positions_on_both_ends() {
        for (href, n, c) in [
            ("a%20b.rs:2:3", 2, 3),
            ("file:///work/a%20b.rs#L12C5-L14C2", 12, 5),
            ("./a b.rs:42-64", 42, 1),
            ("/work/a b.rs#l4", 4, 1),
            ("a b.rs", 1, 1),
        ] {
            assert_eq!(
                file(href, "/work"),
                Some(Location {
                    path: "a b.rs".into(),
                    line: n,
                    column: c
                })
            );
        }
        for href in [
            "",
            "../secret",
            "%2e%2e/secret",
            "file://host/etc/foo",
            "file://localhost/work/a",
            "/worktree/other",
            "file:///work/a?pwd",
            "/work/../work/b",
            "a/%2f/b",
            "a/%5Cfoo",
            "a%3Fb",
            "a%00",
            "a%E2%80%AE",
            "a:%23",
            "%FF",
            "%zz",
            "/tmp/x",
            "foo//a",
            "a/./b",
            "a#fragment",
            "javascript:alert(1)",
            "https://x/a",
        ] {
            assert!(file(href, "/work").is_none(), "{href}");
        }
    }
}
