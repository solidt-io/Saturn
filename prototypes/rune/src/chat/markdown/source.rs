//! Compatibility with Saturn's fence captions and image destinations.
//! Input edits are mapped back to the original bytes for selection and Find.
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use rune_kit_core::markdown::{InputEdit, InputTransform};
use std::ops::Range;

#[derive(Debug)]
pub(super) struct Fence {
    title: Option<String>,
    lang: String,
    text: String,
    complete: bool,
}

impl Fence {
    pub(super) fn matches(&self, lang: &str, body: &str) -> bool {
        self.lang.eq_ignore_ascii_case(lang) && self.text == body
    }
    pub(super) fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }
    pub(super) fn complete(&self) -> bool {
        self.complete
    }
}

fn caption(meta: &str) -> Option<String> {
    // Quoted values can include spaces. Only whole attributes are recognised.
    let mut at = 0;
    for field in meta.split_whitespace() {
        at += meta[at..].find(field)?;
        let from = at;
        at += field.len();
        let Some((name, _)) = field.split_once('=') else {
            continue;
        };
        if !["title", "file", "filename"]
            .iter()
            .any(|key| name.eq_ignore_ascii_case(key))
        {
            continue;
        }
        let value = &meta[from + name.len() + 1..];
        let value = match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split_once(q).map(|(name, _)| name),
            _ => field.split_once('=').map(|(_, value)| value),
        };
        if let Some(value) = value.filter(|v| !v.trim().is_empty()) {
            return Some(value.into());
        }
    }
    let mut fallback = None;
    let mut windows = false;
    for field in meta.split_whitespace() {
        if field.contains('\\') {
            if windows {
                continue;
            }
            if !field.contains('=') {
                windows = true;
            }
            if field.starts_with('\\') {
                continue;
            }
        }
        let field_norm = field.replace('\\', "/");
        let s = if field_norm.as_bytes().get(1) == Some(&b':') && field_norm[2..].starts_with('/') {
            &field_norm[2..]
        } else {
            &field_norm
        };
        let name = s
            .strip_prefix("~/")
            .or_else(|| s.strip_prefix('/'))
            .unwrap_or(s);
        let name = name.trim_start_matches("../").trim_start_matches("./");
        if name.starts_with(['-', '/'])
            || !name.chars().all(|c| {
                c.is_alphanumeric()
                    || matches!(
                        c,
                        '_' | '@' | '.' | '/' | '+' | '$' | '-' | '(' | ')' | '[' | ']' | '\u{0300}'
                            ..='\u{036f}'
                    )
            })
        {
            continue;
        }
        let Some((stem, ext)) = name.rsplit_once('.') else {
            continue;
        };
        if ext.is_empty() {
            continue;
        }
        if name.starts_with('.') && !name.contains('/') {
            if name[1..].starts_with(char::is_alphabetic) {
                fallback.get_or_insert(field.to_owned());
            }
            continue;
        }
        if stem.is_empty()
            || stem.starts_with(['$', '+']) && stem[1..].starts_with(char::is_numeric)
            || !ext.bytes().all(|c| c.is_ascii_alphanumeric())
        {
            continue;
        }
        let mut pairs = Vec::new();
        let mut valid = true;
        for c in stem.chars() {
            match c {
                '[' => pairs.push(']'),
                '(' => pairs.push(')'),
                ']' | ')' if pairs.pop() != Some(c) => {
                    valid = false;
                    break;
                }
                _ => {}
            }
        }
        if valid && pairs.is_empty() {
            return Some(field.into());
        }
    }
    fallback
}

/// Metadata is strictly auxiliary. An unmatched or incomplete source may
/// render, but a shell action is available only for identical closed fences.
pub(super) fn fences(value: &str) -> Vec<Fence> {
    if !value.contains("```") && !value.contains("~~~") {
        return Vec::new();
    }
    let mut iter = Parser::new(value).into_offset_iter();
    let mut fences = Vec::new();
    while let Some((ev, range)) = iter.next() {
        if let Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) = ev {
            let info = info.trim();
            let (lang, meta) = info.split_once(char::is_whitespace).unwrap_or((info, ""));
            let source = &value[range.clone()];
            let opening = source.trim_start().chars().next().unwrap_or('`');
            let width = source
                .trim_start()
                .chars()
                .take_while(|c| *c == opening)
                .count();
            let complete = width >= 3
                && source
                    .trim_end()
                    .rsplit_once('\n')
                    .is_some_and(|(_, last)| {
                        let last = last.trim();
                        last.len() >= width && last.chars().all(|c| c == opening)
                    });
            let mut text = String::new();
            for (event, _) in iter.by_ref() {
                match event {
                    Event::Text(s) => text.push_str(&s),
                    Event::End(TagEnd::CodeBlock) => break,
                    _ => {}
                }
            }
            if text.ends_with('\n') {
                text.pop();
            }
            fences.push(Fence {
                lang: lang.into(),
                title: caption(meta),
                text,
                complete,
            });
        }
    }
    fences
}

fn bare_image(s: &str) -> Option<Range<usize>> {
    let (alt, _) = s.strip_prefix("![")?.split_once("](")?;
    if alt.contains(']') {
        return None;
    }
    let start = 4 + alt.len();
    let path = s.get(start..)?;
    if path.starts_with(['<', ' ']) {
        return None;
    }
    let mut depth = 0u32;
    for (i, c) in path.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => {
                let raw = &path[..i];
                let end = raw.split_once(" \"").map_or(i, |(file, _)| file.len());
                let file = &raw[..end];
                if file.ends_with(' ') || !file.contains(' ') {
                    return None;
                }
                let (_, ext) = file.rsplit_once('.')?;
                if !["png", "jpg", "jpeg", "webp", "gif"]
                    .iter()
                    .any(|typ| ext.eq_ignore_ascii_case(typ))
                {
                    return None;
                }
                return Some(start..start + end);
            }
            ')' => depth -= 1,
            '\n' | '\r' | '<' | '>' => return None,
            _ => {}
        }
    }
    None
}

/// Markdown's \\| escape means a *double* bar in TeX. Use a single
/// vertical bar and an empty group instead. Distinguish it from literal
/// TeX in the input so table exports can reproduce the original spelling.
pub(super) fn bar(raw: &str) -> Option<String> {
    if !raw.contains('|') || (!raw.contains('$') && !raw.contains(r"\(") && !raw.contains(r"\[")) {
        return None;
    }
    // A long literal run of TeX groups must not amplify a hostile table
    // into an arbitrarily large replacement string for every pipe.
    for command in [r"\vert", r"\lvert", r"\rvert"] {
        let marker = format!("{command}{{}}");
        if !raw.contains(&marker) {
            return Some(marker);
        }
    }
    None
}

fn compatible_input(raw: &str) -> Vec<InputEdit> {
    let bar = bar(raw);
    let escapes = raw.contains(r"\$") || raw.contains(r"\(") || raw.contains(r"\[");
    if !raw.contains("![") && bar.is_none() && !escapes {
        return Vec::new();
    }
    let mut protected = Vec::new();
    let mut edits = Vec::new();
    let mut end = 0;
    // The parser used for this pass does not split GFM cells. A pipe
    // inside math must not count as a column separator on the next pass.
    for (event, range) in Parser::new_ext(raw, Options::ENABLE_MATH).into_offset_iter() {
        if range.start < end {
            continue;
        }
        match event {
            Event::Code(_)
            | Event::Start(Tag::CodeBlock(_) | Tag::Image { .. } | Tag::Link { .. }) => {
                end = range.end;
                protected.push(range);
            }
            Event::InlineMath(_) | Event::DisplayMath(_) => {
                protected.push(range.clone());
                let math = &raw[range.clone()];
                let Some(marker) = bar.as_deref() else {
                    continue;
                };
                if !math.contains('|') {
                    continue;
                }
                let prefix = &raw[..range.start];
                if prefix
                    .rsplit(['|', '\n'])
                    .next()
                    .is_some_and(|s| prefix[..prefix.len() - s.len()].ends_with('|'))
                {
                    for (n, _) in math.match_indices('|') {
                        if !math[..n].ends_with('\\') {
                            let start = range.start + n;
                            edits.push(InputEdit::new(start..start + 1, marker));
                        }
                    }
                }
                end = range.end;
            }
            Event::Text(_) if raw[range.start..].starts_with("![") => {
                let tail = &raw[range.start..];
                let tail = &tail[..tail.floor_char_boundary(tail.len().min(4096))];
                if let Some(r) = bare_image(tail) {
                    edits.push(InputEdit::new(
                        range.start + r.start..range.start + r.end,
                        format!("<{}>", &tail[r.clone()]),
                    ));
                    end = range.start + r.end;
                    protected.push(range.start..end);
                }
            }
            _ => {}
        }
    }
    if escapes {
        let mut skip = 0;
        let last_close = raw.rfind(r"\)").unwrap_or(0);
        let last_display = raw.rfind(r"\]").unwrap_or(0);
        for (i, _) in raw.match_indices('\\') {
            if i < skip
                || !matches!(raw.as_bytes().get(i + 1), Some(b'$' | b'(' | b'['))
                || raw[..i].bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1
            {
                continue;
            }
            if let Some(span) = protected.get(protected.partition_point(|span| span.end <= i))
                && span.contains(&i)
            {
                skip = span.end;
                continue;
            }
            let tail = &raw[i + 1..];
            let end = match tail.as_bytes().first() {
                Some(b'(') if i < last_close => tail.find(r"\)"),
                Some(b'[') if i < last_display => tail.find(r"\]"),
                _ => None,
            };
            if let Some(n) = end {
                skip = i + n + 3;
                if let Some(marker) = bar.as_deref()
                    && tail[..n].contains('|')
                    && raw[..i]
                        .rsplit('\n')
                        .next()
                        .is_some_and(|s| s.contains('|'))
                {
                    for (n, _) in tail[..n].match_indices('|') {
                        if !tail[..n].ends_with('\\') {
                            edits.push(InputEdit::new(i + n + 1..i + n + 2, marker));
                        }
                    }
                }
            } else {
                // Saturn keeps escaped dollars and unfinished TeX openers
                // literally visible. CommonMark would consume their slash.
                edits.push(InputEdit::insert(i, r"\\"));
            }
        }
        edits.sort_by_key(|edit| edit.range.start);
    }
    edits
}

pub(in crate::chat) fn transform() -> InputTransform {
    InputTransform::new(compatible_input).key("saturn-images-and-math-v2")
}
