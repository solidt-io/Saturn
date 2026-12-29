//! Copy what the user sees, in row order, including nested tables. Resolve
//! by Rune's enclosing block and table ordinal, never by header text.
use super::*;
use rune_kit_core::markdown::{Inline, Style, Table};
use rune_ui::{Align, ClipboardContent};
use unicode_width::UnicodeWidthStr;

const LIMIT: usize = 4 * 1024 * 1024;

fn nested<'a>(block: &'a Block, skip: &mut usize) -> Option<&'a Table> {
    match block {
        Block::Table(table) if *skip == 0 => Some(table),
        Block::Table(_) => {
            *skip -= 1;
            None
        }
        Block::Quote(list) => list.iter().find_map(|b| nested(b, skip)),
        Block::List { items, .. } => items.iter().flatten().find_map(|b| nested(b, skip)),
        _ => None,
    }
}

fn lookup<'a>(blocks: &'a [Block], key: &str, mut sub_index: usize) -> Option<&'a Table> {
    let i = key.strip_prefix('b')?.parse::<usize>().ok()?;
    nested(blocks.get(i)?, &mut sub_index)
}

pub(super) fn frames(doc: Markdown, d: &Rc<Document>) -> Markdown {
    let context = d.clone();
    doc.table_frame(move |grid, frame| {
        let (key, sub) = (frame.key.to_owned(), frame.sub_index);
        let id = format!("{}-table-{}-{sub}", context.id, key.trim_start_matches('b'));
        let trigger = format!("{id}-copy");
        let done = context.copied.as_ref() == Some(&trigger);
        let t = &context.theme;
        let blocks = context.blocks.clone();
        let marker = context.bar.clone();
        let button = tool(
            trigger.clone(),
            if done { "check" } else { "copy" },
            "Copy table",
            14.,
            t,
        )
        .radius(7.)
        .fill(c(t.elevated))
        .border(1., c(t.divider))
        .group_opacity(
            if done || cfg!(target_arch = "wasm32") {
                1.
            } else {
                0.
            },
            1.,
        )
        .pin(None, Some(2.), Some(2.), None)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let Some(table) = lookup(&blocks, &key, sub) else {
                s.notice = Some("The table changed. Try again.".into());
                return;
            };
            if table.rows.len().saturating_mul(table.head.len()) > 65_536 {
                s.notice = Some("This table is too large to copy.".into());
                return;
            }
            let mut table = table.clone();
            if let Some(marker) = marker.as_deref() {
                restore_bars(&mut table, marker);
            }
            let table = Rc::new(table);
            let mut items = Vec::new();
            for format in ["Chat", "Markdown", "CSV", "HTML", "PNG"] {
                let table = table.clone();
                let trigger = trigger.clone();
                items.push((
                    format,
                    action(move |s, tx| match serialize(&table, format, &s.theme) {
                        Ok(data) => {
                            let id = trigger.clone();
                            tx.copy_rich_then(data, move |s: &mut State, result, tx| {
                                if result.is_ok() {
                                    host::interaction_mut(s).copied = Some((id, 0.));
                                    tx.request_poll();
                                } else {
                                    s.notice = Some("Could not copy table.".into());
                                }
                            });
                        }
                        Err(problem) => s.notice = Some(problem.into()),
                    }),
                ));
            }
            let at = tx.press_point().map(|p| PointerPress {
                x: p.window_x,
                y: p.window_y,
            });
            popup::open(
                s,
                Panel::Menu {
                    title: "Copy table",
                    at,
                    items,
                },
                tx,
            );
        });
        col()
            .key(id)
            .w_full()
            .min_w(0.)
            .hover_group()
            // Touch screens have no hover. Leave room for the visible
            // control outside even a horizontally scrolling table.
            .pt(if cfg!(target_arch = "wasm32") {
                32.
            } else {
                0.
            })
            .child(grid)
            .child(button)
    })
}

pub(super) fn restore_bars(table: &mut Table, marker: &str) {
    for cell in table.head.iter_mut().chain(table.rows.iter_mut().flatten()) {
        let offsets = cell
            .text
            .match_indices(marker)
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if offsets.is_empty() {
            continue;
        }
        let position = |value: usize| {
            value.saturating_sub(offsets.partition_point(|i| *i < value) * (marker.len() - 1))
        };
        for (start, end, _) in &mut cell.spans {
            *start = position(*start as usize) as u32;
            *end = position(*end as usize) as u32;
        }
        for (start, end, _) in &mut cell.links {
            *start = position(*start);
            *end = position(*end);
        }
        cell.text = cell.text.replace(marker, "|");
    }
}

pub(super) fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn csv(s: &str) -> String {
    if s.contains([',', '"', '\r', '\n', '\u{2028}', '\u{2029}']) || s.trim() != s {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

fn plain(cell: &Inline) -> String {
    let mut pads = cell
        .spans
        .iter()
        .filter_map(|&(a, b, style)| (style == Style::CodePad).then_some(a as usize..b as usize))
        .collect::<Vec<_>>();
    pads.sort_by_key(|r| r.start);
    let mut start = 0;
    let mut out = String::new();
    for range in pads {
        if let Some(prefix) = cell.text.get(start..range.start) {
            out.push_str(prefix);
            start = range.end;
        }
    }
    out.push_str(cell.text.get(start..).unwrap_or_default());
    out.replace(['\r', '\n'], " ")
}

fn fence(text: &str, min: usize) -> String {
    let n = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat((n + 1).max(min))
}

fn markup(cell: &Inline, html: bool) -> String {
    let text = &cell.text;
    let mut runs = Vec::new();
    for &(a, b, kind) in &cell.spans {
        let (a, b) = (a as usize, b as usize);
        let Some(inner) = text.get(a..b).filter(|s| !s.is_empty()) else {
            continue;
        };
        let (open, close) = match kind {
            Style::CodePad => ("".to_owned(), "".to_owned()),
            Style::Code if html => ("<code>".into(), "</code>".into()),
            Style::Code => {
                let mut ticks = fence(inner, 1);
                let mut end = ticks.clone();
                if inner.starts_with('`')
                    || inner.ends_with('`')
                    || inner.starts_with(' ') && inner.ends_with(' ')
                {
                    ticks.push(' ');
                    end.insert(0, ' ');
                }
                (ticks, end)
            }
            Style::Strong | Style::Em | Style::Strike => {
                let (tag, marker) = match kind {
                    Style::Strong => ("strong", "**"),
                    Style::Em => ("em", "*"),
                    _ => ("del", "~~"),
                };
                if html {
                    (format!("<{tag}>"), format!("</{tag}>"))
                } else {
                    (marker.into(), marker.into())
                }
            }
            Style::Math => ("".to_owned(), "".to_owned()),
            Style::Link => continue,
        };
        runs.push((a, b, kind, open, close));
    }
    for (a, b, href) in &cell.links {
        if !web(href) || href.chars().any(char::is_control) {
            continue;
        }
        let (open, close) = if html {
            (format!("<a href=\"{}\">", escape(href)), "</a>".into())
        } else {
            (
                "[".into(),
                format!(
                    "]({})",
                    href.replace(')', "%29")
                        .replace('(', "%28")
                        .replace('|', "%7C")
                ),
            )
        };
        runs.push((*a, *b, Style::Link, open, close));
    }
    runs.sort_by_key(|(a, b, ..)| (*a, std::cmp::Reverse(*b)));
    let mut stack = Vec::<(usize, Style, String)>::new();
    let mut runs = runs.into_iter().peekable();
    let mut out = String::new();
    for (i, c) in text.char_indices() {
        while stack.last().is_some_and(|(b, _, _)| *b <= i) {
            out.push_str(&stack.pop().unwrap().2);
        }
        while runs.peek().is_some_and(|(a, ..)| *a <= i) {
            let (_, b, kind, start, end) = runs.next().unwrap();
            out.push_str(&start);
            stack.push((b, kind, end));
        }
        let style = stack.last().map(|(_, kind, _)| *kind);
        if style == Some(Style::CodePad) {
            continue;
        }
        if c == '\n' {
            out.push_str("<br>");
            continue;
        }
        if html {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                _ => out.push(c),
            }
        } else {
            if c == '|'
                || !matches!(style, Some(Style::Code | Style::Math))
                    && matches!(c, '\\' | '`' | '[' | ']' | '*' | '_' | '~' | '<' | '>')
            {
                out.push('\\');
            }
            out.push(c);
        }
    }
    for (_, _, end) in stack.into_iter().rev() {
        out.push_str(&end);
    }
    out
}

fn rows(t: &Table) -> impl Iterator<Item = &Vec<Inline>> {
    std::iter::once(&t.head).chain(t.rows.iter())
}

fn formatted(t: &Table, html: bool) -> String {
    let mut result = String::new();
    if html {
        result.push_str("<table><thead>");
    }
    for (i, row) in rows(t).enumerate() {
        if html {
            if i == 1 {
                result.push_str("</thead><tbody>");
            }
            result.push_str("<tr>");
            let kind = if i == 0 { "th" } else { "td" };
            for (cell, align) in row.iter().zip(t.align.iter()) {
                let prop = match align {
                    Align::Center => " align=\"center\"",
                    Align::End => " align=\"right\"",
                    _ => "",
                };
                result.push_str(&format!("<{kind}{prop}>{}</{kind}>", markup(cell, true)));
            }
            result.push_str("</tr>");
        } else {
            if i > 0 {
                result.push('\n');
            }
            let cells = row
                .iter()
                .map(|cell| markup(cell, false))
                .collect::<Vec<_>>()
                .join(" | ");
            result.push_str(&format!("| {cells} |"));
            if i == 0 {
                let div = t
                    .align
                    .iter()
                    .map(|a| match a {
                        Align::Center => ":---:",
                        Align::End => "---:",
                        _ => "---",
                    })
                    .collect::<Vec<_>>()
                    .join(" | ");
                result.push_str(&format!("\n| {div} |"));
            }
        }
    }
    if html {
        result.push_str(if t.rows.is_empty() {
            "</thead></table>"
        } else {
            "</tbody></table>"
        });
    }
    result
}

fn aligned(t: &Table) -> Result<String, &'static str> {
    let mut widths = vec![1; t.head.len()];
    let grid = rows(t)
        .map(|row| {
            row.iter()
                .zip(&mut widths)
                .map(|(cell, w)| {
                    let text = plain(cell);
                    *w = (*w).max(text.width());
                    text
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    if widths.iter().sum::<usize>().saturating_mul(grid.len()) > LIMIT {
        return Err("The aligned table is too large. Copy CSV instead.");
    }
    let mut lines = Vec::new();
    for (i, row) in grid.iter().enumerate() {
        let line = row
            .iter()
            .zip(widths.iter().zip(&t.align))
            .map(|(txt, (w, a))| {
                let pad = w.saturating_sub(txt.width());
                let left = match a {
                    Align::Center => pad / 2,
                    Align::End => pad,
                    _ => 0,
                };
                format!("{}{}{}", " ".repeat(left), txt, " ".repeat(pad - left))
            })
            .collect::<Vec<_>>()
            .join("  ");
        lines.push(line.trim_end().to_owned());
        if i == 0 {
            lines.push(
                widths
                    .iter()
                    .map(|w| "-".repeat(*w))
                    .collect::<Vec<_>>()
                    .join("  "),
            );
        }
    }
    Ok(lines.join("\n"))
}

fn serialize(
    t: &Table,
    format: &str,
    theme: &Appearance,
) -> Result<ClipboardContent, &'static str> {
    if rows(t).flatten().map(|cell| cell.text.len()).sum::<usize>() > LIMIT {
        return Err("This table is too large to copy.");
    }
    let data = match format {
        "CSV" => ClipboardContent::new(
            rows(t)
                .map(|row| {
                    row.iter()
                        .map(|x| csv(&plain(x)))
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        "Markdown" => ClipboardContent::new(formatted(t, false)),
        "HTML" => {
            let value = formatted(t, true);
            ClipboardContent::new(value.clone()).with_html(value)
        }
        "Chat" => {
            let text = aligned(t)?;
            let delimiter = fence(&text, 3);
            ClipboardContent::new(format!("{delimiter}\n{text}\n{delimiter}")).with_html(format!(
                "<meta charset=\"utf-8\"><pre>{}</pre>",
                escape(&text)
            ))
        }
        "PNG" => ClipboardContent::default().with_image(png(t, theme)?),
        _ => return Err("Unsupported clipboard format."),
    };
    Ok(data)
}

/// A bounded, self-contained vector document with escaped text and a bundled
/// font. This captures the whole table, including columns outside the viewport.
fn png(t: &Table, theme: &Appearance) -> Result<rune_ui::ClipboardImage, &'static str> {
    use rune_ui::{ClipboardImage, SvgRasterOptions, svg_rgba_with_options};
    use std::fmt::Write as _;
    let large = "This table is too large for a PNG. Copy CSV instead.";
    let problem = "The table image could not be rendered.";
    let mut widths = vec![40; t.head.len()];
    let count = t.rows.len() + 1;
    if count > 112 || widths.len() > 80 {
        return Err(large);
    }
    for cells in rows(t) {
        for (cell, w) in cells.iter().zip(&mut widths) {
            *w = (*w).max(plain(cell).width() * 9 + 28);
        }
    }
    let width: usize = widths.iter().sum();
    let height = count * 36;
    if width > 4096 || width == 0 || width * height > 4_000_000 {
        return Err(large);
    }
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">"##
    );
    for (i, cells) in rows(t).enumerate() {
        let y = i * 36;
        let fill = if i == 0 {
            theme.selected
        } else if i % 2 == 0 {
            theme.panel
        } else {
            theme.background
        };
        let mut x = 0;
        for (cell, (&w, a)) in cells.iter().zip(widths.iter().zip(&t.align)) {
            let value = plain(cell);
            let pad = w.saturating_sub(value.width() * 9);
            let tx = x + match a {
                Align::Center => pad / 2,
                Align::End => pad - 14,
                _ => 14,
            };
            write!(svg,r##"<rect x="{x}" y="{y}" width="{w}" height="36" fill="#{fill:06x}" stroke="#{:06x}"/><text x="{tx}" y="{}" font-family="DejaVu Sans Mono" font-size="14" fill="#{:06x}">{}</text>"##,theme.divider,y+23,theme.text,escape(&value)).map_err(|_|problem)?;
            x += w;
        }
    }
    svg.push_str("</svg>");
    let scale = if width.max(height) <= 1600 { 2 } else { 1 };
    let opts = SvgRasterOptions::new((width.max(height) * scale) as u32)
        .font_bytes(crate::style::FONTS[4].to_vec());
    let (w, h, pixels) = svg_rgba_with_options(svg.as_bytes(), &opts).map_err(|_| problem)?;
    ClipboardImage::from_rgba(w, h, &pixels).ok_or(problem)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn table(markdown: &str) -> Table {
        let blocks = parsed(markdown);
        lookup(&blocks, "b0", 0).expect("a table").clone()
    }
    fn parsed(markdown: &str) -> Rc<Vec<Block>> {
        parse_cached_with_transform(markdown, dialect(), &source::transform())
    }
    #[test]
    fn plain_rich_and_raster_copy() {
        let t = table("| Name | Count |\n| --- | ---: |\n| Apples, red | 3 |\n| `Å` | 4 |");
        let theme = Appearance::default();
        let data = |format: &str| serialize(&t, format, &theme).unwrap();
        assert_eq!(data("CSV").text(), "Name,Count\n\"Apples, red\",3\nÅ,4");
        let md = data("Markdown");
        assert!(md.text().contains("`Å`"), "{}", md.text());
        assert!(md.text().contains("---:"));
        let html = data("HTML");
        assert!(html.text().contains("<table>") && html.html().unwrap().contains("<code>Å</code>"));
        let chat = data("Chat");
        assert!(chat.text().starts_with("```\nName"));
        assert!(chat.html().unwrap().contains("<pre>"));
        assert!(data("PNG").image().unwrap().png().starts_with(b"\x89PNG"));
    }
    #[test]
    fn table_scan_is_structural_and_active_attributes_are_rejected() {
        let input = "> | Name | Count |\n> | --- | --- |\n> | **A** | 4 |\n>\n> | Name | Count |\n> | --- | --- |\n> | [B](javascript:bad) | <script> |";
        let blocks = parsed(input);
        let first = lookup(&blocks, "b0", 0).unwrap();
        let second = lookup(&blocks, "b0", 1).unwrap();
        assert_eq!(first.rows[0][0].text, "A");
        assert_eq!(second.rows[0][0].text, "B");
        assert!(lookup(&blocks, "b0", 2).is_none());
        let source = formatted(second, true);
        assert!(
            !source.contains("javascript:") && !source.contains("<script>"),
            "{source}"
        );
    }
}
