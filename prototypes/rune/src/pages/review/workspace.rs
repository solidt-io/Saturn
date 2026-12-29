//! A checkout belongs to the shell session and the exact head returned by
//! forge.workspace. Comments are never moved across revisions.
use super::*;

const PAGE: usize = 160;

#[derive(Default)]
pub(super) struct Checkout {
    session: String,
    title: String,
    head: String,
    dirty: bool,
    changed: bool,
    files: Vec<Patch>,
    comments: Vec<Value>,
    selected: usize,
    offset: usize,
    search: TextEdit,
}

#[derive(Default)]
struct Patch {
    name: String,
    path: Option<String>,
    lines: Vec<DiffLine>,
    additions: usize,
    deletions: usize,
}

#[derive(Default)]
struct DiffLine {
    text: String,
    old: Option<usize>,
    new: Option<usize>,
}

fn path(raw: &str) -> Option<&str> {
    let name = raw.trim_end_matches('\t');
    if name.is_empty()
        || name.contains(['\\', '\0', '\r', '\n', '\t'])
        || name.starts_with('"')
        || name.split('/').any(|p| matches!(p, "" | "." | ".."))
    {
        return None;
    }
    Some(name)
}

fn parse(patch: &str) -> Vec<Patch> {
    let mut files = Vec::<Patch>::new();
    let mut tracking = None;
    for line in patch.lines() {
        if let Some(head) = line.strip_prefix("diff --git ") {
            let label = head.rsplit_once(" b/").map_or(head, |(_, name)| name);
            files.push(Patch {
                name: label.into(),
                ..Default::default()
            });
            tracking = None;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        let mut row = DiffLine {
            text: line.to_owned(),
            ..Default::default()
        };
        if let Some(hunk) = line.strip_prefix("@@ ") {
            let mut fields = hunk.split_whitespace();
            let start = |field: &str| field.split(',').next()?.parse::<usize>().ok();
            let old = fields
                .next()
                .and_then(|n| n.strip_prefix('-'))
                .and_then(start);
            let new = fields
                .next()
                .and_then(|n| n.strip_prefix('+'))
                .and_then(start);
            tracking = old.zip(new);
        } else if let Some((old, new)) = tracking.as_mut() {
            if line.starts_with(['-', ' ']) {
                row.old = Some(*old);
                *old = old.saturating_add(1);
            }
            if line.starts_with(['+', ' ']) {
                row.new = Some(*new);
                *new = new.saturating_add(1);
            }
            file.additions += usize::from(line.starts_with('+'));
            file.deletions += usize::from(line.starts_with('-'));
        } else if let Some(name) = line
            .strip_prefix("+++ b/")
            .or_else(|| line.strip_prefix("rename to "))
        {
            file.name = name.trim_end_matches('\t').into();
            file.path = path(name).map(str::to_owned);
        }
        file.lines.push(row);
    }
    files
}

fn current(s: &State) -> Option<&Checkout> {
    let id = s.active.as_ref()?;
    s.pages.review.checkouts.iter().find(|r| &r.session == id)
}

fn current_mut(s: &mut State) -> Option<&mut Checkout> {
    let id = s.active.as_ref()?;
    s.pages
        .review
        .checkouts
        .iter_mut()
        .find(|r| &r.session == id)
}

pub(crate) fn available(s: &State) -> bool {
    current(s).is_some() && super::super::available(s, "review")
        && crate::settings::packages::native(s, "review")
}

pub(crate) fn show(s: &mut State) {
    if current(s).is_none() || !super::super::enter_native(s,"review") {
        s.notice = Some("This session has no active review workspace.".into());
        return;
    }
    s.pages.review.workspace = true;
}

pub(super) fn remove(s: &mut State, id: &str) {
    s.pages.review.checkouts.retain(|w| w.session != id);
}

pub(super) fn checkout(s: &mut State, location: Option<(String, usize)>, tx: &mut Tx) {
    let Some(item) = super::current(s).filter(|item| item.kind != ForgeItemKind::Issue) else {
        return;
    };
    let id = reference(item);
    let title = format!("{} #{} · {}", item.repo, item.number, item.title);
    let detail = &s.pages.review.detail;
    let revision = detail["head"].as_str().map(str::to_owned);
    let comments = detail["comments"].as_array().cloned().unwrap_or_default();
    call(
        s,
        "",
        "forge.workspace",
        id.clone(),
        tx,
        move |s, mut result, tx| {
            let session: Session = serde_json::from_value(result["session"].take())?;
            let sid = session.id.clone();
            let head = result["head"].as_str().unwrap_or_default().to_owned();
            let dirty = result["dirty"] == true;
            let changed = revision.as_ref().is_some_and(|h| h != &head);
            let same_revision = !head.is_empty() && revision.as_ref() == Some(&head);
            let files = parse(result["diff"].as_str().unwrap_or_default());
            let target = location.filter(|(file, _)| {
                same_revision && files.iter().any(|f| f.path.as_ref() == Some(file))
            });
            let selected = target
                .as_ref()
                .and_then(|(file, _)| files.iter().position(|f| f.path.as_ref() == Some(file)))
                .unwrap_or(0);
            let offset = target
                .as_ref()
                .and_then(|(_, line)| {
                    files[selected]
                        .lines
                        .iter()
                        .position(|l| l.new == Some(*line))
                })
                .map_or(0, |i| i / PAGE * PAGE);
            let checkout = Checkout {
                session: sid.clone(),
                head,
                dirty,
                changed,
                title,
                files,
                selected,
                offset,
                comments: if same_revision { comments } else { vec![] },
                ..Default::default()
            };
            s.put_session("", session);
            remove(s, &sid);
            s.pages.review.checkouts.push_front(checkout);
            s.pages.review.checkouts.truncate(8);
            if s.page == "review" && s.pages.review.selected.as_ref() == Some(&id) && enabled(s)
                && crate::settings::packages::native(s, "review") {
                s.open(&sid, tx);
                if let Some((file, line)) = target.filter(|_| !dirty) {
                    crate::editor::open_at(s, file, line, tx);
                } else {
                    show(s);
                }
            } else {
                s.notice = Some("Review checkout ready in its session.".into());
            }
            Ok(())
        },
    );
}

fn select(s: &mut State, i: usize) {
    if let Some(w) = current_mut(s)
        && i < w.files.len()
    {
        w.selected = i;
        w.offset = 0;
    }
}

fn file_list(s: &State, w: &Checkout, narrow: bool) -> El {
    let t = &s.theme;
    let mut list = scroll("review-workspace-files").gap(3.);
    let query = w.search.text.trim().to_lowercase();
    for (i, file) in w.files.iter().enumerate() {
        if !query.is_empty() && !file.name.to_lowercase().contains(&query) {
            continue;
        }
        let active = i == w.selected;
        list = list.child(
            btn(t, format!("review-file-{i}"), &file.name)
                .h(34.)
                .radius(7.)
                .fill(if active {
                    c(t.selected)
                } else {
                    Color::TRANSPARENT
                })
                .child(flex(label(&file.name, 12., 500., t.text).truncate()))
                .child(mono(format!("+{}", file.additions), 11., t.idle))
                .child(mono(format!("−{}", file.deletions), 11., t.error))
                .on_press(move |s: &mut State| select(s, i)),
        );
    }
    let body = col()
        .padding(10.)
        .gap(8.)
        .child(
            text_input(&w.search, TextStyle::new(13., 400.))
                .key("review-file-filter")
                .label("Filter changed files")
                .placeholder("Filter changed files", c(t.muted))
                .color(c(t.text))
                .radius(8.)
                .padding(8.)
                .h(34.)
                .fill(c(t.elevated))
                .single_line()
                .on_edit_opt(|s: &mut State| current_mut(s).map(|w| &mut w.search)),
        )
        .child(list);
    if narrow {
        body.h(148.).w_full()
    } else {
        body.w(290.).h_full()
    }
}

fn open_line(s: &mut State, line: usize, tx: &mut Tx) {
    if !available(s) {
        return;
    }
    let Some(w) = current(s) else { return };
    let Some(path) = w.files.get(w.selected).and_then(|f| f.path.clone()) else {
        return;
    };
    s.pages.review.workspace = false;
    crate::editor::open_at(s, path, line.max(1), tx);
}

fn diff(s: &State, w: &Checkout, file: &Patch) -> El {
    let t = &s.theme;
    let mut title = line()
        .w_full()
        .child(flex(mono(&file.name, 13., t.text).truncate()));
    let first = file.lines.iter().find_map(|line| line.new).unwrap_or(1);
    if file.path.is_some() {
        title = title.child(
            button(t, "review-workspace-editor", "Open file", true)
                .on_press(move |s: &mut State, tx: &mut Tx| open_line(s, first, tx)),
        );
    }
    let n = file.lines.len();
    let end = (w.offset + PAGE).min(n);
    if n > PAGE {
        title = title.child(hint(t, &format!("{}–{end} of {n}", w.offset + 1)));
        for (next, key, ico) in [(false, "previous", "back"), (true, "next", "chev-r")] {
            if (next && end < n) || (!next && w.offset > 0) {
                title = title.child(tool(t, format!("review-page-{key}"), ico, key).on_press(
                    move |s: &mut State| {
                        if let Some(w) = current_mut(s) {
                            w.offset = if next {
                                w.offset + PAGE
                            } else {
                                w.offset.saturating_sub(PAGE)
                            };
                        }
                    },
                ));
            }
        }
    }
    let mut code = scroll(&format!("review-hunks-{}-{}", w.selected, w.offset));
    let mut comments = HashMap::<usize, Vec<&Value>>::new();
    for note in &w.comments {
        if note["path"] == file.name
            && let Some(n) = note["line"].as_u64()
        {
            comments.entry(n as usize).or_default().push(note);
        }
    }
    for (i, row) in file.lines.iter().enumerate().take(end).skip(w.offset) {
        let number = |n: Option<usize>| n.map_or_else(String::new, |v| v.to_string());
        let (bg, fg) = match (row.old, row.new) {
            (Some(_), None) => (c(t.error).alpha(0.13), t.text),
            (None, Some(_)) => (c(t.idle).alpha(0.13), t.text),
            (None, None) => (c(t.accent).alpha(0.08), t.accent),
            _ => (Color::TRANSPARENT, t.text),
        };
        let mut line_number = line()
            .w(84.)
            .h(20.)
            .px(4.)
            .child(mono(number(row.old), 11., t.dim).w(34.))
            .child(mono(number(row.new), 11., t.muted).w(34.));
        if let Some(n) = row.new
            && file.path.is_some()
        {
            line_number = line_number
                .key(format!("review-line-{i}"))
                .role("button")
                .label(format!("Open line {n}"))
                .focusable(true)
                .hover(c(t.hover))
                .on_press(move |s: &mut State, tx: &mut Tx| open_line(s, n, tx));
        }
        code = code.child(
            rune_ui::row()
                .fill(bg)
                .w_full()
                .py(1.)
                .child(line_number)
                .child(
                    mono(&row.text, t.code_font, fg)
                        .w(0.)
                        .min_w(0.)
                        .grow(1.)
                        .wrap()
                        .selectable(true),
                ),
        );
        if let Some(n) = row.new
            && let Some(list) = comments.remove(&n)
        {
            for note in list {
                code = code.child(
                    panel(t)
                        .key(format!(
                            "review-annotation-{n}-{}",
                            note["at"].as_str().unwrap_or_default()
                        ))
                        .child(label(
                            note["author"].as_str().unwrap_or("Reviewer"),
                            12.,
                            600.,
                            t.accent,
                        ))
                        .child(
                            label(note["body"].as_str().unwrap_or_default(), 13., 400., t.text)
                                .wrap()
                                .selectable(true),
                        ),
                );
            }
        }
    }
    col()
        .h_full()
        .w_full()
        .min_w(0.)
        .min_h(0.)
        .gap(8.)
        .padding(10.)
        .child(title)
        .child(code)
}

pub(super) fn render(s: &State, narrow: bool) -> Option<El> {
    let w = current(s)?;
    let t = &s.theme;
    let mut bar = line()
        .h(46.)
        .px(14.)
        .w_full()
        .child(
            tool(t, "review-workspace-back", "back", "Back to Code review")
                .on_press(|s: &mut State, tx: &mut Tx| s.dispatch("review", tx)),
        )
        .child(icon("branch", 15., t.accent))
        .child(flex(label(&w.title, 14., 600., t.text).truncate()));
    if !narrow {
        bar = bar
            .child(
                mono(w.head.chars().take(12).collect::<String>(), 11.5, t.muted).selectable(true),
            )
            .child(chip(t, format!("{} files", w.files.len()), t.accent));
    }
    bar = bar.child(
        button(t, "review-workspace-session", "Open session", false)
            .on_press(|s: &mut State, tx: &mut Tx| s.dispatch("chat", tx)),
    );
    let mut page = pane().key("review-workspace").child(bar).child(rule(t));
    for (active, message) in [
        (
            w.dirty,
            "The checkout has local edits. Line numbers in the editor may differ from this patch.",
        ),
        (
            w.changed,
            "The pull request changed. Showing the latest revision without outdated annotations.",
        ),
    ] {
        if active {
            page = page.child(label(message, 12., 500., t.waiting).wrap().px(14.).py(8.));
        }
    }
    let Some(file) = w.files.get(w.selected) else {
        return Some(page.child(note(t, "No changed files in this revision.").padding(20.)));
    };
    let mut layout = if narrow { col() } else { row() };
    layout = layout.child(file_list(s, w, narrow));
    let code = diff(s, w, file);
    layout = layout.child(if narrow {
        code.h(0.).grow(1.)
    } else {
        code.w(0.).grow(1.)
    });
    Some(page.child(flex(layout.w_full())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unified_diff_numbers_preserve_context_and_never_treat_hunk_text_as_a_path() {
        let files = parse(
            "diff --git a/a b/a\n--- a/a\n+++ b/path with spaces\n@@ -5,2 +9,3 @@\n a\n-x\n+y\n+++ b/attacker\n\\ No newline at end of file\ndiff --git a/b b/b\n--- a/b\n+++ /dev/null\n@@ -1 +0,0 @@\n-old",
        );
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path.as_deref(), Some("path with spaces"));
        assert_eq!(files[0].additions, 2);
        assert_eq!(files[0].deletions, 1);
        assert_eq!(files[0].lines[4].old, Some(5));
        assert_eq!(files[0].lines[4].new, Some(9));
        assert_eq!(files[0].lines[5].new, None);
        assert_eq!(files[0].lines[7].new, Some(11));
        assert!(files[1].path.is_none());
        assert_eq!(path("../secret"), None);
        assert_eq!(path("/absolute"), None);
    }
}
