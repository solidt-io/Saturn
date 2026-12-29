//! Both the turn snapshot and working tree use Git's unified hunk coordinates.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

const PAGE: usize = 500;

#[derive(Clone, Copy, Default)]
pub(super) struct Controls {
    version: u64,
    split: bool,
    select: bool,
    first: Option<usize>,
    invalid: bool,
    extra: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Meta,
    Context,
    Added,
    Removed,
}

struct Line {
    text: String,
    number: usize,
    old: usize,
    kind: Kind,
}

fn bounds(raw: &str) -> Option<(usize, usize)> {
    let mut fields = raw.strip_prefix("@@ -")?.split_whitespace();
    let number = |raw: &str| raw.split(',').next()?.parse::<usize>().ok();
    let old = number(fields.next()?)?;
    let new = number(fields.next()?.strip_prefix('+')?)?;
    (fields.next()? == "@@").then_some((old, new))
}

fn parse(text: &str, new_file: bool, limit: usize) -> Vec<Line> {
    let mut old = 0usize;
    let mut new = usize::from(new_file);
    text.lines()
        .take(limit)
        .map(|raw| {
            let mut line = Line {
                text: raw.to_owned(),
                number: 0,
                old,
                kind: Kind::Meta,
            };
            if let Some((a, b)) = bounds(raw) {
                old = a;
                new = b;
            } else if old != 0 || new != 0 {
                match raw.as_bytes().first() {
                    Some(b'-') => {
                        line.kind = Kind::Removed;
                        line.number = old;
                        old = old.saturating_add(1);
                    }
                    Some(b'+') => {
                        line.kind = Kind::Added;
                        line.number = new;
                        new = new.saturating_add(1);
                    }
                    Some(b' ') => {
                        line.kind = Kind::Context;
                        line.number = new;
                        new = new.saturating_add(1);
                        old = old.saturating_add(1);
                    }
                    _ => {}
                }
            }
            line
        })
        .collect()
}

#[derive(PartialEq, Debug)]
enum Pair {
    Header(usize),
    Sides(Option<usize>, Option<usize>),
}

fn pairs(rows: &[Line]) -> Vec<Pair> {
    let mut out = vec![];
    let mut i = 0;
    while let Some(row) = rows.get(i) {
        match row.kind {
            Kind::Meta => {
                out.push(Pair::Header(i));
                i += 1;
            }
            Kind::Context => {
                out.push(Pair::Sides(Some(i), Some(i)));
                i += 1;
            }
            _ => {
                let start = i;
                while rows.get(i).is_some_and(|x| x.kind == Kind::Removed) {
                    i += 1;
                }
                let middle = i;
                while rows.get(i).is_some_and(|x| x.kind == Kind::Added) {
                    i += 1;
                }
                for j in 0..(middle - start).max(i - middle) {
                    out.push(Pair::Sides(
                        (start + j < middle).then_some(start + j),
                        (middle + j < i).then_some(middle + j),
                    ));
                }
            }
        }
    }
    out
}

fn quote(path: &str, lines: &[Line], a: usize, b: usize) -> Option<String> {
    let range = lines.get(a.min(b)..=a.max(b))?;
    let first = range.first()?;
    let last = range.last()?;
    let removed = first.kind == Kind::Removed;
    if removed != (last.kind == Kind::Removed)
        || range.iter().any(|r| r.kind == Kind::Meta || r.number == 0)
    {
        return None;
    }
    let mut out = format!("{path}:{}", first.number);
    if a != b {
        out.push_str(&format!("-{}", last.number));
    }
    if removed {
        out.push_str(" (removed)");
    }
    out.push('\n');
    for line in range
        .iter()
        .filter(|r| (r.kind == Kind::Removed) == removed)
    {
        out.push_str("> ");
        out.push_str(line.text.get(1..)?);
        out.push('\n');
    }
    Some(out)
}

struct Patch {
    session: String,
    generation: u64,
    key: String,
    path: String,
    rows: Vec<Line>,
    controls: Controls,
}

impl Patch {
    fn active(&self, s: &State) -> bool {
        s.active.as_deref() == Some(&self.session) && s.chat.generation == self.generation
    }

    fn set(&self, s: &mut State, edit: impl FnOnce(&mut Controls)) {
        if !self.active(s) {
            return;
        }
        let mut controls = self.controls;
        edit(&mut controls);
        let all = &mut s.chat.workspace.controls;
        if all.len() >= 128 && !all.contains_key(&self.key) {
            all.clear();
        }
        all.insert(self.key.clone(), controls);
    }

    fn choose(&self, s: &mut State, i: usize, tx: &mut Tx) {
        if !self.active(s) {
            return;
        }
        if self.controls.select && self.controls.first.is_none() {
            self.set(s, |c| c.first = Some(i));
            return;
        }
        if let Some(text) = quote(&self.path, &self.rows, self.controls.first.unwrap_or(i), i) {
            self.set(s, |c| {
                c.first = None;
                c.select = false;
                c.invalid = false;
            });
            insert(s, &text, tx);
        } else {
            self.set(s, |c| {
                c.invalid = true;
                c.first = None;
            });
        }
    }

    fn cell(self: &Rc<Self>, i: usize, left: bool, t: &Appearance) -> El {
        let item = &self.rows[i];
        let context = left && item.kind == Kind::Context;
        let number = if context { item.old } else { item.number };
        let tone = match item.kind {
            Kind::Added => t.idle,
            Kind::Removed => t.error,
            Kind::Context => t.text,
            Kind::Meta => t.dim,
        };
        let mut line = row().w_full().min_w(0.).gap(5.).py(2.);
        let selected = self.controls.first == Some(i);
        if selected {
            line = line.fill(c(t.selected));
        } else if matches!(item.kind, Kind::Added | Kind::Removed) {
            line = line.fill(c(tone).alpha(0.06));
        }
        if number > 0 && !context {
            let caption = format!(
                "Comment on {} line {number}",
                match item.kind {
                    Kind::Added => "added",
                    Kind::Removed => "removed",
                    _ => "context",
                }
            );
            let view = self.clone();
            line = line
                .key(format!("{}-line-{i}", self.key))
                .role("button")
                .label(caption)
                .focusable(true)
                .hover(c(t.hover))
                .on_press(move |s: &mut State, tx: &mut Tx| view.choose(s, i, tx));
        }
        let number = if number > 0 {
            number.to_string()
        } else {
            String::new()
        };
        line.child(
            mono(number, 11., if selected { t.accent } else { t.dim })
                .w(44.)
                .pl(4.),
        )
        .child(
            mono(&item.text, t.small_font, tone)
                .w(0.)
                .grow(1.)
                .min_w(0.)
                .wrap(),
        )
    }
}

pub(in crate::chat) fn patch(
    s: &State,
    session_id: &str,
    key: &str,
    path: &str,
    new_file: bool,
    contents: &str,
) -> El {
    let t = &s.theme;
    let mut fingerprint = DefaultHasher::new();
    (session_id, path, contents, new_file).hash(&mut fingerprint);
    let version = fingerprint.finish();
    let controls = s
        .chat
        .workspace
        .controls
        .get(key)
        .copied()
        .filter(|c| c.version == version)
        .unwrap_or(Controls {
            version,
            ..Default::default()
        });
    let limit = PAGE.saturating_add(controls.extra);
    let mut rows = parse(contents, new_file, limit.saturating_add(1));
    let more = rows.len() > limit;
    rows.truncate(limit);
    if rows.is_empty() {
        return small("Empty file", t).padding(10.);
    }
    let view = Rc::new(Patch {
        session: session_id.into(),
        generation: s.chat.generation,
        key: key.into(),
        path: path.into(),
        rows,
        controls,
    });
    let toggle = view.clone();
    let range = view.clone();
    let choose = if controls.select {
        "Cancel selection"
    } else {
        "Select lines"
    };
    let mut bar = row()
        .w_full()
        .center_y()
        .gap(5.)
        .px(5.)
        .flex_wrap()
        .child(
            button(format!("{key}-split"), "Side by side", t)
                .child(label(
                    "Side by side",
                    12.,
                    500.,
                    if controls.split { t.accent } else { t.muted },
                ))
                .on_press(move |s: &mut State| toggle.set(s, |c| c.split = !c.split)),
        )
        .child(
            button(format!("{key}-range"), choose, t)
                .child(label(choose, 12., 500., t.muted))
                .on_press(move |s: &mut State| {
                    range.set(s, |c| {
                        c.select = !c.select;
                        c.invalid = false;
                        c.first = None;
                    })
                }),
        );
    if controls.select {
        let message = if controls.invalid {
            "Choose lines from one side and one hunk"
        } else if controls.first.is_some() {
            "Choose the last line"
        } else {
            "Choose the first line"
        };
        bar = bar.child(
            label(
                message,
                12.,
                400.,
                if controls.invalid { t.error } else { t.muted },
            )
            .wrap(),
        );
    }
    let mut body = col()
        .key(format!("{key}-patch"))
        .w_full()
        .min_w(0.)
        .py(5.)
        .fill(c(t.code))
        .child(bar);
    if controls.split {
        for pair in pairs(&view.rows) {
            let half = |id: Option<usize>, left: bool| {
                let cell = id.map_or_else(el, |i| view.cell(i, left, t));
                cell.w(0.).grow(1.).min_w(0.)
            };
            body = body.child(match pair {
                Pair::Header(i) => view.cell(i, false, t),
                Pair::Sides(old, new) => row()
                    .w_full()
                    .min_w(0.)
                    .gap(4.)
                    .child(half(old, true))
                    .child(half(new, false)),
            });
        }
    } else {
        for i in 0..view.rows.len() {
            body = body.child(view.cell(i, false, t));
        }
    }
    if more {
        body = body.child(
            button(format!("{key}-more"), "Show more lines", t)
                .child(label("Show more lines", 12., 500., t.accent))
                .on_press(move |s: &mut State| {
                    view.set(s, |c| c.extra = c.extra.saturating_add(PAGE))
                }),
        );
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    const PATCH: &str = "--- a/lib.rs\n+++ b/lib.rs\n@@ -5,4 +8,3 @@ fn test\n keep\n-a\n-b\n+c\n end\n@@ -11 +21 @@\n later\n";

    #[test]
    fn line_numbers_and_quotes_match_the_selected_side_and_hunk() {
        let rows = parse(PATCH, false, PAGE);
        assert!(quote("file", &rows, 1, 1).is_none());
        assert_eq!(
            quote("file", &rows, 5, 4).as_deref(),
            Some("file:6-7 (removed)\n> a\n> b\n")
        );
        assert_eq!(
            quote("file", &rows, 3, 7).as_deref(),
            Some("file:8-10\n> keep\n> c\n> end\n")
        );
        assert!(quote("file", &rows, 4, 6).is_none());
        assert!(quote("file", &rows, 7, 9).is_none());
        assert_eq!(
            quote("file", &rows, 9, 9).as_deref(),
            Some("file:21\n> later\n")
        );
        assert_eq!(rows[7].old, 8);
        let pairs = pairs(&rows);
        assert_eq!(pairs[4], Pair::Sides(Some(4), Some(6)));
        assert_eq!(pairs[5], Pair::Sides(Some(5), None));
    }

    #[test]
    fn new_files_and_large_diffs_are_bounded_and_keep_unicode() {
        let raw = "+Ændring\n".repeat(900);
        let rows = parse(&raw, true, PAGE);
        assert_eq!(rows.len(), PAGE);
        assert_eq!(
            quote("ø.rs", &rows, 499, 499).as_deref(),
            Some("ø.rs:500\n> Ændring\n")
        );
        assert_eq!(pairs(&rows)[0], Pair::Sides(None, Some(0)));
        assert!(quote("ø.rs", &rows, 499, 500).is_none());
    }
}
