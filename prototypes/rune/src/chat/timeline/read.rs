//! Render bounded Read/read_file excerpts. Recognize the original line
//! conventions from T3 Code's itemDetail.ts (MIT, LICENSE-T3). An ambiguous
//! line or partial range leaves the raw output available, with no fake links.
use super::*;
use markdown_host::Source;
use rune_kit_core::{
    Kit,
    syntax::{Highlighter, SyntaxTheme, lang_for_path},
};

const MAX_LINES: usize = 2000;
const MAX_BYTES: usize = 100_000;
const LAST_LINE: usize = i32::MAX as usize;

#[derive(Debug, Eq, PartialEq)]
struct Excerpt<'a> {
    first: usize,
    lines: Vec<&'a str>,
}

#[derive(Copy, Clone)]
enum Prefix {
    Colon,
    Arrow,
    Tab,
}

fn number(s: &str) -> Option<usize> {
    if !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().filter(|n| (1..=LAST_LINE).contains(n))
}

fn strip(s: &str, prefix: Prefix) -> Option<(usize, &str)> {
    let s = s.trim_start_matches(' ');
    let (n, text) = match prefix {
        Prefix::Colon => {
            let (n, text) = s.split_once(':')?;
            (n, text.strip_prefix(' ').unwrap_or(text))
        }
        Prefix::Arrow => s.split_once('→')?,
        Prefix::Tab => {
            let (n, text) = s.split_once('\t')?;
            (n.trim_end_matches(' '), text)
        }
    };
    Some((number(n)?, text))
}

fn excerpt<'a>(detail: &str, raw: &'a str) -> Option<Excerpt<'a>> {
    if raw.is_empty() || raw.len() > MAX_BYTES {
        return None;
    }
    let mut first = None;
    let mut expected = None;
    let mut prefix = None;
    let mut text = raw;
    if let Some((header, body)) = raw
        .strip_prefix("Read file ")
        .and_then(|s| s.split_once('\n'))
        && let Some((_, range)) = header.trim_end_matches('\r').rsplit_once(", lines ")
    {
        let (start, end) = range.split_once('-')?;
        let n = number(start)?;
        expected = Some(number(end)?.checked_sub(n)? + 1);
        prefix = Some(Prefix::Colon);
        first = Some(n);
        text = body;
    }
    let mut lines = text
        .split('\n')
        .take(MAX_LINES + 2)
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect::<Vec<_>>();
    if lines.last() == Some(&"") && Some(lines.len()) != expected {
        lines.pop();
    }
    if lines.is_empty() || lines.len() > MAX_LINES || expected.is_some_and(|n| n != lines.len()) {
        return None;
    }
    if first.is_none() {
        for style in [Prefix::Tab, Prefix::Arrow] {
            if let Some((n, _)) = strip(lines[0], style) {
                prefix = Some(style);
                first = Some(n);
                break;
            }
        }
    }
    let first = first.unwrap_or_else(|| {
        serde_json::from_str::<Value>(detail)
            .ok()
            .and_then(|input| {
                ["offset", "startLine"].iter().find_map(|field| {
                    input[*field]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .filter(|n| *n > 0)
                })
            })
            .unwrap_or(1)
    });
    if first.checked_add(lines.len() - 1)? > LAST_LINE {
        return None;
    }
    if let Some(style) = prefix {
        for (i, line) in lines.iter_mut().enumerate() {
            let (n, content) = strip(line, style)?;
            if n != first + i {
                return None;
            }
            *line = content;
        }
    }
    Some(Excerpt { first, lines })
}

pub(super) fn copy(id: String, name: &str, text: &str, t: &Appearance) -> El {
    let data = text.to_owned();
    tool(id, "copy", name, 13., t).on_press(move |_: &mut State, tx: &mut Tx| tx.copy(&data))
}

pub(super) fn panel(s: &State, it: &Item, raw: El) -> El {
    let Item::Tool {
        id,
        name,
        detail,
        summary,
        output: Some(output),
        status: ToolStatus::Done,
        ..
    } = it
    else {
        return raw;
    };
    if !name.eq_ignore_ascii_case("read") && !name.eq_ignore_ascii_case("read_file") {
        return raw;
    }
    let Some(source) = Source::from_item(s, summary).map(Rc::new) else {
        return raw;
    };
    let Some(data) = excerpt(detail, output) else {
        return raw;
    };
    let t = &s.theme;
    let first = data.first;
    let last = first + data.lines.len() - 1;
    let title = format!("{} · {first}–{last}", source.path);
    let path = source.clone();
    let code = data.lines.join("\n");
    let header = row()
        .w_full()
        .min_w(0.)
        .center_y()
        .gap(6.)
        .child(
            label(&title, t.small_font, 500., t.working)
                .truncate()
                .grow(1.)
                .shrink()
                .focusable(true)
                .role("button")
                .label(&title)
                .key(key("read", id))
                .on_press(move |s: &mut State, tx: &mut Tx| path.open(s, first, tx)),
        )
        .child(copy(key("read-copy", id), "Copy code", &code, t));
    let mut gutter = col()
        .items_end()
        .pr(10.)
        .border_sides([0., 1., 0., 0.], c(t.divider));
    for n in first..=last {
        let path = source.clone();
        gutter = gutter.child(
            mono(n.to_string(), 12., t.muted)
                .h(20.)
                .font(TextStyle::new(12., 400.).mono().lh(20.))
                .role("button")
                .focusable(true)
                .key(format!("chat-read-{id}-{n}"))
                .label(format!("Open line {n}"))
                .hover(c(t.hover))
                .on_press(move |s: &mut State, tx: &mut Tx| path.open(s, n, tx)),
        );
    }
    let lang = lang_for_path(&source.path);
    let theme = SyntaxTheme::from_kit(&Kit::neutral(c(t.side).luminance() < 0.45));
    let spans = Highlighter::builtin().shared_color_spans(lang, &code, &theme, 0);
    let mut text = mono(code, 12., t.text)
        .font(TextStyle::new(12., 400.).mono().lh(20.))
        .selectable(true);
    if let Some(spans) = spans {
        text = text.color_spans_shared(spans);
    }
    let (open, head) = disclosure(s, key("read-raw", id), "Raw tool data", false);
    let open = open || conversation::reveals(s, id);
    let mut body = col()
        .w_full()
        .min_w(0.)
        .padding(10.)
        .gap(6.)
        .child(header)
        .child(
            row()
                .key(key("read-code", id))
                .w_full()
                .scroll_x()
                .gap(12.)
                .child(gutter)
                .child(text),
        )
        .child(
            head.child(chevron(open, t))
                .child(small("Raw tool data", t)),
        );
    if open {
        body = body.child(raw);
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_numbering_and_plain_offsets() {
        for (input, raw) in [
            ("", "Read file a.rs, lines 3-4\r\n 3: let x\r\n4:  = 5;\r\n"),
            ("", "  3→let x\n  4→ = 5;"),
            ("", "  3 \tlet x\n4\t = 5;"),
            (r#"{"startLine":3}"#, "let x\n = 5;"),
            (r#"{"offset":3,"startLine":7}"#, "let x\n = 5;\n"),
        ] {
            assert_eq!(
                excerpt(input, raw),
                Some(Excerpt {
                    first: 3,
                    lines: vec!["let x", " = 5;"]
                })
            );
        }
        assert_eq!(
            excerpt("", "Read file x, lines 1-2\n1: a\n2:\n")
                .unwrap()
                .lines,
            ["a", ""]
        );
    }

    #[test]
    fn reject_unsafe_sizes_overflow_and_inconsistent_ranges() {
        for raw in [
            "",
            "Read file x, lines 5-2\n5: a",
            "Read file x, lines 1-2\n1:a",
            " 1\talpha\n 3\tbeta",
            "1→first\nsecond",
        ] {
            assert!(excerpt("", raw).is_none());
        }
        assert!(excerpt(r#"{"offset":2147483647}"#, "x\ny").is_none());
        assert!(excerpt("", &"x".repeat(MAX_BYTES + 1)).is_none());
        assert!(excerpt("", &"x\n".repeat(MAX_LINES + 1)).is_none());
    }
}
