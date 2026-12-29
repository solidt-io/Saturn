//! Rune's TextEdit indexes UTF-8 bytes. Motions and operators move by
//! grapheme cluster, keeping combining marks and multi-codepoint emoji intact.
use rune_ui::TextEdit;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn step(text: &TextEdit, at: usize, right: bool) -> usize {
    if right {
        at + text.text[at..]
            .graphemes(true)
            .next()
            .map(str::len)
            .unwrap_or_default()
    } else {
        text.text[..at]
            .grapheme_indices(true)
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or_default()
    }
}

pub(super) fn line_count(text: &TextEdit) -> usize {
    text.line_of_byte(text.text.len()) + 1
}

fn word(text: &TextEdit, mut pos: usize, key: &str) -> usize {
    let class = |at| match text.text[at..].chars().next() {
        Some(c) if c.is_whitespace() => 0,
        Some(c) if c.is_alphanumeric() || c == '_' || matches!(key, "B" | "E" | "W") => 1,
        Some(_) => 2,
        None => 3,
    };
    let next = |at| step(text, at, true);
    let prev = |at| step(text, at, false);
    match key {
        "b" | "B" => {
            pos = prev(pos);
            while pos > 0 && class(pos) == 0 {
                pos = prev(pos);
            }
            let kind = class(pos);
            while pos > 0 && class(prev(pos)) == kind {
                pos = prev(pos);
            }
        }
        "w" | "W" => {
            let kind = class(pos);
            while pos < text.text.len() && class(pos) == kind {
                pos = next(pos);
            }
            while pos < text.text.len() && class(pos) == 0 {
                pos = next(pos);
            }
        }
        _ => {
            pos = next(pos);
            while pos < text.text.len() && class(pos) == 0 {
                pos = next(pos);
            }
            let kind = class(pos);
            while pos < text.text.len() && class(next(pos)) == kind {
                pos = next(pos);
            }
        }
    }
    pos
}

pub(super) fn last_char(text: &TextEdit, row: usize) -> usize {
    let end = text.line_range(row).end;
    if end == text.line_range(row).start {
        end
    } else {
        step(text, end, false)
    }
}

pub(super) fn motion(
    text: &TextEdit,
    mut pos: usize,
    key: &str,
    count: usize,
    preferred: &mut Option<usize>,
) -> Option<usize> {
    let row = text.line_of_byte(pos);
    let times = count.max(1);
    let last = line_count(text) - 1;
    if matches!(key, "j" | "k" | "up" | "down" | "enter") {
        let destination = if matches!(key, "up" | "k") {
            row.saturating_sub(times)
        } else {
            (row + times).min(last)
        };
        let column = *preferred.get_or_insert_with(|| {
            text.text[text.line_range(row).start..pos]
                .graphemes(true)
                .count()
        });
        let target = &text.text[text.line_range(destination)];
        let byte = target.grapheme_indices(true).nth(column).map(|(i, _)| i);
        return Some(byte.map_or_else(
            || last_char(text, destination),
            |byte| text.line_range(destination).start + byte,
        ));
    }
    *preferred = None;
    let start = text.line_range(row).start;
    match key {
        "0" | "home" => pos = start,
        "^" => {
            let line = &text.text[text.line_range(row)];
            pos = start + line.find(|c: char| !c.is_whitespace()).unwrap_or_default();
        }
        "$" | "end" => pos = last_char(text, (row + times - 1).min(last)),
        "G" | "gg" => {
            pos = text
                .line_range(if count == 0 && key == "G" {
                    last
                } else {
                    (times - 1).min(last)
                })
                .start
        }
        "h" | "left" | "backspace" => {
            for _ in 0..times {
                if pos <= start {
                    break;
                }
                pos = step(text, pos, false);
            }
        }
        "l" | "right" => {
            let end = last_char(text, row);
            for _ in 0..times {
                if pos >= end {
                    break;
                }
                pos = step(text, pos, true);
            }
        }
        "w" | "b" | "e" | "W" | "B" | "E" => {
            for _ in 0..times {
                let target = word(text, pos, key);
                if target == pos {
                    break;
                }
                pos = target;
            }
        }
        _ => return None,
    }
    Some(pos)
}

/// Linewise selections include the newline when present. The last line of a
/// file can be unterminated and must remain selectable.
pub(super) fn lines(text: &TextEdit, first: usize, last: usize) -> Range<usize> {
    let end = if last + 1 < line_count(text) {
        text.line_range(last + 1).start
    } else {
        text.text.len()
    };
    text.line_range(first).start..end
}

pub(super) fn selection(
    text: &TextEdit,
    anchor: usize,
    head: usize,
    linewise: bool,
) -> Range<usize> {
    let start = anchor.min(head);
    let end = anchor.max(head);
    if linewise {
        lines(text, text.line_of_byte(start), text.line_of_byte(end))
    } else {
        start..step(text, end, true)
    }
}

/// Conventional inner/around word, string and delimiter-pair objects.
pub(super) fn object(
    text: &TextEdit,
    cursor: usize,
    key: &str,
    count: usize,
    around: bool,
) -> Option<Range<usize>> {
    let source = &text.text;
    let times = count.max(1);
    if matches!(key, "w" | "W") {
        let c = |i: usize| match source[i..].chars().next() {
            None => 3,
            Some(ch) if ch.is_whitespace() => 0,
            Some(ch) if ch.is_alphanumeric() || ch == '_' || key == "W" => 1,
            _ => 2,
        };
        let mut start = cursor;
        let mut end = cursor;
        let kind = c(cursor);
        if kind == 3 {
            return None;
        }
        while start > 0 && c(step(text, start, false)) == kind {
            start = step(text, start, false);
        }
        for n in 0..times {
            if n > 0 {
                while end < source.len() && c(end) == 0 {
                    end = step(text, end, true)
                }
            }
            if end == source.len() {
                break;
            }
            let kind = c(end);
            while end < source.len() && c(end) == kind {
                end = step(text, end, true)
            }
        }
        if around {
            let at = end;
            while end < source.len() && c(end) == 0 && !source[end..].starts_with('\n') {
                end = step(text, end, true)
            }
            if at == end {
                while start > 0
                    && c(step(text, start, false)) == 0
                    && !source[..start].ends_with('\n')
                {
                    start = step(text, start, false)
                }
            }
        }
        return Some(start..end);
    }
    let (left, right) = match key {
        "(" | ")" | "b" => ('(', ')'),
        "[" | "]" => ('[', ']'),
        "{" | "}" | "B" => ('{', '}'),
        "<" | ">" => ('<', '>'),
        "\"" | "'" | "`" => {
            let c = key.chars().next()?;
            (c, c)
        }
        _ => return None,
    };
    let mut opened = vec![];
    let mut found = 0;
    let mut escaped = false;
    for (i, ch) in source.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == left && (left != right || opened.is_empty()) {
            opened.push(i);
        } else if ch == right
            && let Some(start) = opened.pop()
            && start <= cursor
            && cursor <= i
        {
            found += 1;
            if found == times {
                return Some(if around { start..i + 1 } else { start + 1..i });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_steps_and_deletes_whole_graphemes_with_combining_marks() {
        let unit = "👩‍💻e\u{301}🙂";
        let source = unit.repeat(1000);
        let edit = TextEdit::new(source.as_str());
        let mut offset = 0;
        for g in source.graphemes(true) {
            let end = step(&edit, offset, true);
            assert_eq!(end - offset, g.len());
            assert_eq!(step(&edit, end, false), offset);
            assert_eq!(&edit.text[selection(&edit, offset, offset, false)], g);
            offset = end;
        }
        assert_eq!(offset, source.len());
    }

    #[test]
    fn motions_use_grapheme_column_and_preserve_it_across_short_lines() {
        let text = TextEdit::new("a🎛️b\n\nxæz");
        let mut preferred = None;
        let pos = motion(&text, 0, "l", 2, &mut preferred).unwrap();
        assert_eq!(text.text[pos..].chars().next(), Some('b'));
        let empty = motion(&text, pos, "j", 1, &mut preferred).unwrap();
        assert_eq!(text.text[empty..].chars().next(), Some('\n'));
        let end = motion(&text, empty, "j", 1, &mut preferred).unwrap();
        assert_eq!(text.text[end..].chars().next(), Some('z'));
        assert_eq!(motion(&text, end, "gg", 0, &mut preferred), Some(0));
        assert_eq!(
            motion(&text, end, "G", 0, &mut preferred),
            Some(text.line_range(2).start)
        );
        assert_eq!(&text.text[selection(&text, end, empty, true)], "\nxæz");
    }

    #[test]
    fn words_distinguish_punctuation_and_whitespace() {
        let text = TextEdit::new("let  _item = a.b");
        assert_eq!(motion(&text, 0, "w", 2, &mut None), Some(11));
        assert_eq!(motion(&text, 5, "e", 1, &mut None), Some(9));
        assert_eq!(motion(&text, 15, "b", 1, &mut None), Some(14));
        assert_eq!(motion(&text, 15, "B", 1, &mut None), Some(13));
    }
}
