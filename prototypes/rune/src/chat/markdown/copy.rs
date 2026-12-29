//! Selection stays in Rune's shaped text tree. Its source map is in UTF-8
//! bytes, including text in nested lists, table cells and inline math.
use super::*;
use rune_kit_core::markdown::MarkdownSourceMap;
use rune_ui::TextSelection;
use std::ops::Range;

pub(super) fn install(doc: Markdown, source: &str) -> Markdown {
    let source = source.to_owned();
    doc.copy_source_with(move |selection, map| selected(&source, selection, map))
}

fn selected(source: &str, selection: &TextSelection, map: &MarkdownSourceMap) -> Option<String> {
    let mut pieces = selection.texts().iter().filter(|part| part.is_selected());
    let first = pieces.next()?;
    let last = pieces.next_back();
    let raw = selection.text();
    // Never let an unaired part of a fold, a trailing source link or a
    // collapsed diagram leak into a partial selection of surrounding prose.
    if selection.truncated()
        || (last.is_some() && (source.contains("<details") || source.contains("mermaid")))
    {
        return Some(raw.to_owned());
    }
    let Some(range) = map.selection_range(selection) else {
        return Some(raw.to_owned());
    };
    if last.is_none() {
        if first.path().contains("/card") || first.path().contains("/source") {
            return Some(raw.to_owned());
        }
        let mapped = wrapped(source, range.clone());
        if mapped != range {
            return source.get(mapped).map(str::to_owned);
        }
        if !first.is_whole()
            || first.path().contains("/th/")
            || first
                .path()
                .split('/')
                .any(|p| p.starts_with('r') && p[1..].parse::<usize>().is_ok())
        {
            return Some(raw.to_owned());
        }
    }
    if !first.is_whole() || last.is_some_and(|last| !last.is_whole()) {
        if first.path().contains("/card")
            || first.path().contains("/th/")
            || last.is_some_and(|last| last.path().contains("/card"))
        {
            return Some(raw.to_owned());
        }
        return source.get(wrapped(source, range)).map(str::to_owned);
    }
    // Rune's whole-block copy preserves nested list indentation, quotes,
    // alignment, heading levels, checked boxes and original delimiters.
    None
}

fn wrapped(src: &str, mut range: Range<usize>) -> Range<usize> {
    for _ in 0..8 {
        let (Some(prefix), Some(suffix)) = (src.get(..range.start), src.get(range.end..)) else {
            break;
        };
        let Some(marker) = ["**", "__", "~~", "`", "*", "_"]
            .into_iter()
            .find(|marker| prefix.ends_with(marker) && suffix.starts_with(marker))
        else {
            break;
        };
        range.start -= marker.len();
        range.end += marker.len();
    }
    range
}
