//! Match the desktop plan presentation and export rules (adapted from T3 Code,
//! MIT, see LICENSE-T3). The original text always remains intact for prompts.
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};
use std::ops::Range;
use unicode_normalization::{UnicodeNormalization, char::decompose_compatible};

pub(super) struct Document {
    pub title: String,
    pub body: String,
    pub long: bool,
}

struct Heading {
    text: String,
    range: Range<usize>,
}

// Ignore headings nested in examples, block quotes, lists and HTML. Decode
// character references in text but leave code spans exactly as authored.
fn headings(source: &str) -> Vec<Heading> {
    let mut result = Vec::new();
    let mut current: Option<Heading> = None;
    let mut depth = 0usize;
    for (event, span) in Parser::new(source).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0 && matches!(tag, Tag::Heading { .. }) {
                    current = Some(Heading {
                        text: String::new(),
                        range: span,
                    });
                }
                depth += 1;
            }
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if depth == 0
                    && let Some(mut h) = current.take()
                {
                    h.text = h.text.trim().to_owned();
                    if !h.text.is_empty() {
                        result.push(h);
                        if result.len() == 2 {
                            break;
                        }
                    }
                }
            }
            Event::Text(text) => {
                if let Some(h) = &mut current {
                    h.text.push_str(&text)
                }
            }
            Event::Code(_) | Event::InlineHtml(_) => {
                if let Some(h) = &mut current {
                    h.text.push_str(&source[span])
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(h) = &mut current {
                    h.text.push(' ')
                }
            }
            _ => {}
        }
    }
    result
}

fn cut_comments(mut s: &str) -> &str {
    loop {
        let start = s.trim_start_matches(['\n', '\r']);
        let Some(rest) = start.trim_start().strip_prefix("<!--") else {
            return start;
        };
        let Some((_, tail)) = rest.split_once("-->") else {
            return start;
        };
        let rest = tail.trim_start_matches([' ', '\t']);
        if !rest.is_empty() && !rest.starts_with(['\n', '\r']) && !rest.starts_with("<!--") {
            return start;
        }
        s = rest;
    }
}

fn collapse(body: &str, max_lines: usize) -> String {
    let Some((index, _)) = body
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .nth(max_lines)
    else {
        return body.into();
    };
    let mut visible = body.lines().take(index).collect::<Vec<_>>().join("\n");
    visible.truncate(visible.trim_end().len());
    // An ellipsis in a code example is misleading. Use the parser's source
    // ranges to close the original fence, including list and quote indentation.
    for (event, span) in Parser::new(body).into_offset_iter() {
        if span.start >= visible.len() {
            break;
        }
        if let Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) = event
            && span.end > visible.len()
            && !body[visible.len()..span.end].trim().is_empty()
        {
            let opening = &body[span.start..];
            let line = &body[..span.start].rsplit('\n').next().unwrap_or("");
            let indent = line
                .chars()
                .map(|ch| {
                    if ch == '>' || ch.is_whitespace() {
                        ch
                    } else {
                        ' '
                    }
                })
                .collect::<String>();
            let fence = opening
                .chars()
                .take_while(|c| *c == '`' || *c == '~')
                .collect::<String>();
            if fence.len() >= 3 {
                visible.push_str(&format!("\n{indent}{fence}"));
            }
        }
    }
    visible.push_str("\n\n...");
    visible
}

impl Document {
    pub(super) fn parse(text: &str, collapsed: bool) -> Self {
        let source = text
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let heads = headings(&source);
        let mut title = String::new();
        let body = if let Some(first) = heads.first() {
            title = first.text.clone();
            let before = cut_comments(&source[..first.range.start]).trim_end();
            let mut end = first.range.end;
            if let Some(second) = heads.get(1)
                && second.text.eq_ignore_ascii_case("summary")
                && source[end..second.range.start].trim().is_empty()
            {
                end = second.range.end;
            }
            let after = source[end..].trim_start_matches('\n').trim_end();
            match (before.is_empty(), after.is_empty()) {
                (true, _) => after.to_owned(),
                (_, true) => before.to_owned(),
                _ => format!("{before}\n\n{after}"),
            }
        } else {
            cut_comments(&source).trim_end().to_owned()
        };
        let long = source.encode_utf16().take(901).count() > 900
            || source.split('\n').take(21).count() > 20;
        Self {
            title,
            body: if collapsed && long {
                collapse(&body, 10)
            } else {
                body
            },
            long,
        }
    }

    pub(super) fn filename(&self) -> String {
        let mut folded = String::new();
        for ch in self.title.to_lowercase().nfc() {
            match ch {
                'æ' => folded.push_str("ae"),
                'œ' => folded.push_str("oe"),
                'ß' => folded.push_str("ss"),
                'þ' => folded.push_str("th"),
                'đ' | 'ð' => folded.push('d'),
                'ł' | 'ŀ' => folded.push('l'),
                'ø' => folded.push('o'),
                'ħ' => folded.push('h'),
                'ı' => folded.push('i'),
                'ĸ' => folded.push('q'),
                'ŋ' | 'ŉ' => folded.push('n'),
                'ŧ' => folded.push('t'),
                '\u{00c0}'..='\u{024f}' | '\u{1e00}'..='\u{1eff}' if ch.is_alphabetic() => {
                    decompose_compatible(ch, |c| {
                        if !matches!(c, '\u{0300}'..='\u{036f}') {
                            folded.push(c)
                        }
                    })
                }
                _ => folded.push(ch),
            }
        }
        let mut name = String::new();
        for ch in folded.chars() {
            if ch.is_alphanumeric() {
                name.push(ch);
            } else if !"`'\".,!?()[]{}".contains(ch)
                && !matches!(ch,'\u{200b}'..='\u{200f}'|'\u{fe00}'..='\u{fe0f}'|'\u{feff}')
                && !name.is_empty()
                && !name.ends_with('-')
            {
                name.push('-');
            }
            if name.len() >= 240 {
                break;
            }
        }
        name.truncate(name.floor_char_boundary(name.len().min(240)));
        name.truncate(name.trim_end_matches('-').len());
        if name.is_empty() {
            name.push_str("plan");
        }
        let device = name
            .strip_prefix("com")
            .or_else(|| name.strip_prefix("lpt"));
        if matches!(name.as_str(), "con" | "prn" | "aux" | "nul")
            || device.is_some_and(|suffix| {
                suffix.chars().count() == 1 && "123456789¹²³".contains(suffix)
            })
        {
            name.push_str("-plan");
        }
        format!("{name}.md")
    }
}

pub(super) fn export(text: &str) -> String {
    format!("{}\n", text.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn headings_and_code_remain_separate_from_the_body() {
        let doc = Document::parse(
            "```sh\n# Not a title\n```\n\n# Release &amp; verify\n\n## Summary\n\nBody",
            false,
        );
        assert_eq!(doc.title, "Release & verify");
        assert_eq!(doc.body, "```sh\n# Not a title\n```\n\nBody");
        let doc = Document::parse(
            "\u{feff}<!-- note -->\r\nMy Plan\r\n===\r\n\r\nSummary\r\n---\r\n\r\nNext step",
            false,
        );
        assert_eq!(doc.title, "My Plan");
        assert_eq!(doc.body, "Next step");
        assert_eq!(Document::parse("```bash\n# Not a title", false).title, "");
        assert_eq!(export("  Hello ø \n\n"), "  Hello ø\n");
    }
    #[test]
    fn filenames_fold_latin_preserve_scripts_and_fit_a_safe_component() {
        for (title, name) in [
            ("Sæt Øst Åben", "saet-ost-aben"),
            ("Café Résumé Plan", "cafe-resume-plan"),
            ("修复登录问题", "修复登录问题"),
            ("Исправить вход", "исправить-вход"),
            ("Σχέδιο για τον Κόσμος", "σχέδιο-για-τον-κόσμος"),
            ("../Ældre filer?", "aeldre-filer"),
            ("CON", "con-plan"),
            ("COM³", "com³-plan"),
            ("LPT1", "lpt1-plan"),
            ("..", "plan"),
        ] {
            assert_eq!(
                Document::parse(&format!("# {title}"), false).filename(),
                format!("{name}.md")
            );
        }
        let long = "a".repeat(237);
        assert_eq!(
            Document::parse(&format!("# {long}𠮷b"), false).filename(),
            format!("{long}.md")
        );
    }
    #[test]
    fn truncated_fences_close_before_ellipsis() {
        assert_eq!(
            collapse("10. ```sh\n    npm i\n    npm test\n    ```\n11. Next", 2),
            "10. ```sh\n    npm i\n    ```\n\n..."
        );
        assert_eq!(
            collapse("- ```sh\n  npm i\n  ```\n- Next\n- More", 4),
            "- ```sh\n  npm i\n  ```\n- Next\n\n..."
        );
        assert_eq!(collapse("A\n\nB", 2), "A\n\nB");
    }
}
