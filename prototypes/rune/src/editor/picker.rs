use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pick {
    Files,
    Buffers,
    Lines,
    Recent,
    Grep,
    Menu(&'static str),
}
impl Pick {
    fn title(self) -> &'static str {
        match self {
            Self::Files => "Find file",
            Self::Buffers => "Switch buffer",
            Self::Lines => "Find line",
            Self::Recent => "Recent files",
            Self::Grep => "Search in files",
            Self::Menu(title) => title,
        }
    }
    fn has_preview(self) -> bool {
        matches!(
            self,
            Self::Files | Self::Buffers | Self::Recent | Self::Grep
        )
    }
}

struct Hit {
    label: String,
    path: String,
    line: Option<usize>,
    choice: Option<usize>,
}

struct Preview {
    path: String,
    lines: Vec<String>,
    error: Option<String>,
}

pub(super) struct Picker {
    mode: Pick,
    input: TextEdit,
    source: Vec<String>,
    choices: Vec<language::Choice>,
    index: usize,
    hits: Vec<Hit>,
    marked: crate::commands::Selection,
    first_until: Option<f64>,
    leave_input: String,
    hint: String,
    due: Option<f64>,
    preview_due: Option<f64>,
    preview_requested: Option<String>,
    preview: Option<Preview>,
}

/// Fuzzy subsequence scorer inspired by fzf/fzy:
/// - Whitespace splits into independent terms (all must match).
/// - Prefers word boundaries (`/`, `_`, `-`, `.`, camelCase), consecutive
///   matches, basename matches, and shorter paths.
pub(crate) fn fuzzy_score(candidate: &str, query: &str) -> Option<i32> {
    let query = query.trim();
    if query.is_empty() {
        return Some(0);
    }
    let cand_chars: Vec<char> = candidate.chars().collect();
    let cand_lower: Vec<char> = cand_chars.iter().map(|c| c.to_ascii_lowercase()).collect();
    let basename_start = cand_chars
        .iter()
        .rposition(|&c| c == '/')
        .map_or(0, |i| i + 1);

    let mut total = 0i32;
    for term in query.split_whitespace() {
        let needle: Vec<char> = term.chars().map(|c| c.to_ascii_lowercase()).collect();
        if needle.is_empty() {
            continue;
        }
        total += score_term(&cand_chars, &cand_lower, basename_start, &needle)?;
    }
    // Gentle preference for shorter paths on ties.
    total -= (cand_chars.len().min(200) as i32) / 4;
    Some(total)
}

fn score_term(
    cand: &[char],
    lower: &[char],
    basename_start: usize,
    needle: &[char],
) -> Option<i32> {
    // Fast-path: check subsequence existence and try starting from basename
    // first so `main.rs` ranks above `a/m/a/i/n/x.rs`.
    let best_full = greedy_score(cand, lower, basename_start, needle, 0)?;
    if basename_start > 0
        && let Some(base) = greedy_score(cand, lower, basename_start, needle, basename_start)
    {
        return Some(best_full.max(base + 24));
    }
    Some(best_full)
}

fn greedy_score(
    cand: &[char],
    lower: &[char],
    basename_start: usize,
    needle: &[char],
    start: usize,
) -> Option<i32> {
    let mut qi = 0usize;
    let mut score = 0i32;
    let mut prev: Option<usize> = None;
    let mut streak = 0i32;
    for i in start..lower.len() {
        if lower[i] == needle[qi] {
            let mut bonus = 10;
            if i == start || i == basename_start {
                bonus += 28;
            } else if i > 0 {
                let before = cand[i - 1];
                if matches!(before, '/' | '_' | '-' | '.' | ' ' | ':') {
                    bonus += 24;
                } else if before.is_ascii_lowercase() && cand[i].is_ascii_uppercase() {
                    bonus += 18;
                }
            }
            if i >= basename_start {
                bonus += 8;
            }
            if let Some(p) = prev {
                if i == p + 1 {
                    streak += 1;
                    bonus += 16 + streak.min(6) * 4;
                } else {
                    streak = 0;
                    let gap = (i - p - 1).min(24) as i32;
                    bonus -= gap * 2;
                }
            }
            score += bonus;
            prev = Some(i);
            qi += 1;
            if qi == needle.len() {
                return Some(score);
            }
        }
    }
    None
}

impl Picker {
    fn schedule_preview(&mut self, tx: &mut Tx) {
        if !self.mode.has_preview() {
            self.preview_due = None;
            return;
        }
        let Some(hit) = self.hits.get(self.index) else {
            self.preview_due = None;
            self.preview = None;
            self.preview_requested = None;
            return;
        };
        if self.preview.as_ref().is_some_and(|p| p.path == hit.path)
            || self.preview_requested.as_deref() == Some(hit.path.as_str())
        {
            self.preview_due = None;
            return;
        }
        let at = tx.clock() + 0.06;
        self.preview_due = Some(at);
        tx.wake_at(at);
    }

    fn filter(&mut self, path: &str, tx: &mut Tx) {
        self.index = 0;
        self.marked.cancel();
        self.first_until = None;
        tx.scroll_to_instant("editor-results", 0., 0.);
        let query = self.input.text.clone();
        if self.mode == Pick::Grep {
            self.hits.clear();
            self.due = None;
            self.preview_due = None;
            if query.trim().is_empty() {
                self.hint = "Type to search the working copy".into();
                self.preview = None;
                self.preview_requested = None;
                return;
            }
            self.hint = "Searching…".into();
            let at = tx.clock() + 0.14;
            self.due = Some(at);
            tx.wake_at(at);
            return;
        }
        let mut ranked: Vec<(i32, usize, &String)> = self
            .source
            .iter()
            .enumerate()
            .filter_map(|(i, name)| Some((fuzzy_score(name, &query)?, i, name)))
            .collect();
        if !query.trim().is_empty() {
            ranked.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| a.2.len().cmp(&b.2.len()))
                    .then_with(|| a.1.cmp(&b.1))
            });
        }
        self.hits = ranked
            .into_iter()
            .take(150)
            .map(|(_, i, name)| {
                if self.mode == Pick::Lines {
                    Hit {
                        label: format!("{} · {name}", i + 1),
                        path: path.to_owned(),
                        line: Some(i + 1),
                        choice: None,
                    }
                } else {
                    Hit {
                        label: name.clone(),
                        path: name.clone(),
                        line: None,
                        choice: matches!(self.mode, Pick::Menu(_)).then_some(i),
                    }
                }
            })
            .collect();
        self.schedule_preview(tx);
    }
}

pub(super) fn menu(
    s: &mut State,
    title: &'static str,
    choices: Vec<language::Choice>,
    tx: &mut Tx,
) {
    show(s, Pick::Menu(title), "", tx);
    if let Some(picker) = s.editor.pane.picker.as_mut() {
        picker.source = choices.iter().map(|choice| choice.label.clone()).collect();
        picker.choices = choices;
        picker.filter("", tx);
    }
}

pub(super) fn show(s: &mut State, mode: Pick, initial: &str, tx: &mut Tx) {
    let pane = &mut s.editor.pane;
    let input = TextEdit::new(initial);
    let id = input.model_id();
    let source = match mode {
        Pick::Recent => pane.recent.clone(),
        Pick::Buffers => pane.tabs.iter().map(|b| b.path.clone()).collect(),
        Pick::Lines => pane
            .current()
            .map(|b| b.text.text.split('\n').map(String::from).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    pane.leader = None;
    pane.picker = Some(Picker {
        mode,
        input,
        source,
        choices: vec![],
        index: 0,
        hits: vec![],
        marked: Default::default(),
        first_until: None,
        leave_input: if s.commands.normal_keys {
            s.commands.hint("nav.normal").into()
        } else {
            String::new()
        },
        hint: "No matches".into(),
        due: None,
        preview_due: None,
        preview_requested: None,
        preview: None,
    });
    tx.focus(FIND, false);
    if mode == Pick::Files {
        request(
            s,
            "composer.paths",
            json!({"path":""}),
            tx,
            move |pane, result, _, tx| {
                let Some(picker) = pane.picker.as_mut().filter(|p| p.input.model_id() == id) else {
                    return;
                };
                match result {
                    Err(error) => picker.hint = error,
                    Ok(data) => {
                        picker.source = data
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|item| {
                                if item["directory"] == false {
                                    item["name"].as_str().map(String::from)
                                } else {
                                    None
                                }
                            })
                            .collect();
                        picker.filter("", tx);
                    }
                }
            },
        );
    } else {
        filter(s, tx);
    }
}

fn filter(s: &mut State, tx: &mut Tx) {
    let pane = &mut s.editor.pane;
    let path = pane.current().map(|b| b.path.clone()).unwrap_or_default();
    if let Some(picker) = &mut pane.picker {
        picker.filter(&path, tx);
    }
}

fn load_preview(s: &mut State, id: u64, path: String, tx: &mut Tx) {
    if let Some(tab) = s.editor.pane.tabs.iter().find(|t| t.path == path) {
        let lines = tab.text.text.lines().take(400).map(String::from).collect();
        if let Some(picker) = s
            .editor
            .pane
            .picker
            .as_mut()
            .filter(|p| p.input.model_id() == id)
        {
            picker.preview_requested = None;
            picker.preview = Some(Preview {
                path,
                lines,
                error: None,
            });
        }
        return;
    }
    if let Some(picker) = s.editor.pane.picker.as_mut() {
        picker.preview_requested = Some(path.clone());
    }
    let wanted = path.clone();
    request(
        s,
        "editor.read",
        json!({"path": path}),
        tx,
        move |pane, result, _, _| {
            let Some(picker) = pane.picker.as_mut().filter(|p| {
                p.input.model_id() == id && p.preview_requested.as_deref() == Some(wanted.as_str())
            }) else {
                return;
            };
            picker.preview_requested = None;
            picker.preview = Some(match result {
                Ok(data) => {
                    let text = data["text"].as_str().unwrap_or_default();
                    Preview {
                        path: wanted,
                        lines: text.lines().take(400).map(String::from).collect(),
                        error: None,
                    }
                }
                Err(err) => Preview {
                    path: wanted,
                    lines: vec![],
                    error: Some(err),
                },
            });
        },
    );
}

/// Debounce remote grep and file preview fetches, rejecting late replies.
pub fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut dirty = false;
    let grep_job = s.editor.pane.picker.as_mut().and_then(|picker| {
        let due = picker.due?;
        if now < due {
            tx.wake_at(due);
            return None;
        }
        picker.due = None;
        Some((
            picker.input.model_id(),
            picker.input.content_revision(),
            picker.input.text.clone(),
        ))
    });
    if let Some((id, revision, query)) = grep_job {
        dirty = true;
        request(
            s,
            "editor.search",
            json!({"query":query}),
            tx,
            move |p, result, _, tx| {
                let Some(picker) = p
                    .picker
                    .as_mut()
                    .filter(|p| p.input.model_id() == id && p.input.content_revision() == revision)
                else {
                    return;
                };
                match result {
                    Err(error) => picker.hint = error,
                    Ok(data) => {
                        picker.hint = "No matches".into();
                        picker.hits = data
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|hit| {
                                let path = hit["path"].as_str()?.to_owned();
                                let line = hit["line"].as_u64()? as usize;
                                let label = format!("{path}:{line}   {}", hit["text"].as_str()?);
                                Some(Hit {
                                    label,
                                    path,
                                    line: Some(line),
                                    choice: None,
                                })
                            })
                            .take(150)
                            .collect();
                        picker.index = 0;
                        picker.schedule_preview(tx);
                    }
                }
            },
        );
    }

    let preview_job = s.editor.pane.picker.as_mut().and_then(|picker| {
        let due = picker.preview_due?;
        if now < due {
            tx.wake_at(due);
            return None;
        }
        picker.preview_due = None;
        let hit = picker.hits.get(picker.index)?;
        Some((picker.input.model_id(), hit.path.clone()))
    });
    if let Some((id, path)) = preview_job {
        dirty = true;
        load_preview(s, id, path, tx);
    }
    dirty
}

fn dismiss(s: &mut State, tx: &mut Tx) {
    s.editor.pane.picker = None;
    if s.ui.editor_open() {
        s.editor.pane.focus(tx);
    }
}

fn choose(s: &mut State, index: usize, tx: &mut Tx) {
    let Some(hit) = s
        .editor
        .pane
        .picker
        .as_ref()
        .and_then(|p| p.hits.get(index))
    else {
        return;
    };
    if let Some(slot) = hit.choice {
        let picker = s.editor.pane.picker.as_mut().unwrap();
        if slot >= picker.choices.len() {
            return;
        }
        let choice = picker.choices.swap_remove(slot);
        dismiss(s, tx);
        if let Err(e) = language::choose(s, choice, tx) {
            s.editor.pane.error = Some(format!("{e:#}"));
        }
        return;
    }
    let (path, line) = (hit.path.clone(), hit.line);
    s.editor.pane.picker = None;
    if !s.ui.editor_open() {
        s.dispatch("open_editor", tx);
    }
    open_file(s, path, line, true, tx);
}

impl Picker {
    fn accepts_paths(&self) -> bool {
        matches!(self.mode, Pick::Files | Pick::Buffers | Pick::Recent)
    }

    fn highlight(&mut self, i: usize, tx: &mut Tx) {
        self.index = i;
        let paths = self
            .hits
            .iter()
            .map(|hit| hit.path.as_str())
            .collect::<Vec<_>>();
        self.marked.move_to(&paths, i);
        self.schedule_preview(tx);
        tx.scroll_into_view(format!("editor-hit-{i}"));
    }

    fn paths(&self) -> String {
        self.hits
            .iter()
            .enumerate()
            .filter(|(i, hit)| {
                if self.marked.visual() {
                    self.marked.marked.contains(&hit.path)
                } else {
                    *i == self.index
                }
            })
            .map(|(_, hit)| hit.path.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let toggle = s.commands.binding(event, tx) == Some("nav.normal");
    let Some(picker) = &mut s.editor.pane.picker else {
        return false;
    };
    if picker.input.is_composing() {
        return false;
    }
    let len = picker.hits.len();
    let i = picker.index;
    let results = tx.focused() == Some("editor-results");
    let first = picker
        .first_until
        .take()
        .is_some_and(|until| until > tx.clock());
    if toggle && picker.accepts_paths() && !picker.leave_input.is_empty() {
        picker.marked.cancel();
        tx.focus(if results { FIND } else { "editor-results" }, true);
        return true;
    }
    if results
        && picker.accepts_paths()
        && !event.mods.ctrl
        && !event.mods.cmd
        && !event.mods.logo
        && !event.mods.alt
        && let Key::Text(text) = &event.key
    {
        match text.as_str() {
            "i" | "/" => {
                picker.marked.cancel();
                tx.focus(FIND, false);
            }
            "G" => {
                if len > 0 {
                    picker.highlight(len - 1, tx)
                }
            }
            "g" if event.mods.shift => {
                if len > 0 {
                    picker.highlight(len - 1, tx)
                }
            }
            "g" if first => {
                if len > 0 {
                    picker.highlight(0, tx)
                }
            }
            "g" => picker.first_until = Some(tx.clock() + 1.),
            "j" | "l" => {
                if len > 0 {
                    picker.highlight((i + 1).min(len - 1), tx)
                }
            }
            "k" | "h" => {
                if len > 0 {
                    picker.highlight(i.saturating_sub(1), tx)
                }
            }
            "v" => {
                if let Some(row) = picker.hits.get(i) {
                    picker.marked.toggle(&row.path)
                }
            }
            "y" if len > 0 => {
                let paths = picker.paths();
                tx.copy(paths);
                picker.marked.cancel();
                s.notice = Some("Copied file paths.".into());
            }
            _ => return false,
        }
        return true;
    }
    match event.key {
        Key::Escape if picker.marked.cancel() => {}
        Key::Escape => dismiss(s, tx),
        Key::Enter => choose(s, i, tx),
        Key::Up | Key::Down | Key::Command('n' | 'p') if len > 0 => {
            let previous = matches!(event.key, Key::Up | Key::Command('p'));
            let next = if previous {
                (i + len - 1) % len
            } else {
                (i + 1) % len
            };
            picker.highlight(next, tx);
        }
        _ => return false,
    }
    true
}

fn preview_pane(picker: &Picker, t: &Appearance) -> El {
    let active_hit = picker.hits.get(picker.index);
    let mut box_el = col()
        .key("editor-preview")
        .w(0.)
        .grow(1.1)
        .shrink()
        .min_w(0.)
        .max_h(430.)
        .fill(c(t.code))
        .radius(8.)
        .border(1., c(t.divider))
        .clip_soft(8.);

    let Some(hit) = active_hit else {
        return box_el.child(label("No file selected", 12., 400., t.dim).padding(12.));
    };

    box_el = box_el.child(
        row()
            .w_full()
            .h(28.)
            .px(10.)
            .center_y()
            .fill(c(t.side))
            .border_sides([0., 0., 1., 0.], c(t.divider))
            .child(mono(&hit.path, 12., t.muted).shrink().ellipsis("…")),
    );

    let Some(preview) = picker.preview.as_ref().filter(|p| p.path == hit.path) else {
        return box_el.child(label("Loading preview…", 12., 400., t.dim).padding(12.));
    };

    if let Some(err) = &preview.error {
        return box_el.child(label(err, 12., 400., t.dim).padding(12.).wrap());
    }

    let focus_line = hit.line.unwrap_or(1).max(1);
    let total = preview.lines.len();
    let window = 26usize;
    let start = if focus_line > window / 2 {
        (focus_line - window / 2).min(total.saturating_sub(1))
    } else {
        0
    };
    let end = (start + window).min(total);
    let mut body = col()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .padding(6.)
        .gap(1.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for idx in start..end {
        let line_no = idx + 1;
        let is_target = hit.line == Some(line_no);
        let text = preview.lines[idx].as_str();
        let mut line_row = row()
            .w_full()
            .px(6.)
            .py(1.)
            .gap(8.)
            .radius(4.)
            .child(mono(format!("{line_no:>4}"), 11.5, t.dim))
            .child(
                mono(text, 12., if is_target { t.text } else { t.muted })
                    .shrink()
                    .ellipsis("…"),
            );
        if is_target {
            line_row = line_row.fill(c(t.selected));
        }
        body = body.child(line_row);
    }
    box_el.child(body)
}

pub(super) fn dialog(picker: &Picker, width: f32, t: &Appearance) -> El {
    let show_preview = picker.mode.has_preview() && width >= 680.;
    let mut list = col()
        .key("editor-results")
        .focusable(picker.accepts_paths() && !picker.leave_input.is_empty())
        .role("listbox")
        .w(if show_preview { 0. } else { width })
        .w_full()
        .max_h(430.)
        .shrink()
        .min_h(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    if show_preview {
        list = list.w(0.).grow(0.95).min_w(0.);
    }
    if picker.hits.is_empty() {
        list = list.child(label(&picker.hint, 12., 400., t.dim).padding(10.).wrap());
    }
    for (i, hit) in picker.hits.iter().enumerate() {
        let active = picker.index == i;
        let mut item = row()
            .key(format!("editor-hit-{i}"))
            .role("option")
            .label(hit.label.clone())
            .w_full()
            .h(28.)
            .center_y()
            .px(7.)
            .radius(6.)
            .hover(c(t.hover));
        if active {
            item = item.fill(c(t.selected));
        }
        if picker.marked.marked.contains(&hit.path) {
            item = item.child(icon("check", 13., t.accent)).gap(6.);
        }
        list = list.child(
            item.child(
                mono(&hit.label, 13., if active { t.text } else { t.muted })
                    .shrink()
                    .ellipsis("…"),
            )
            .on_press(move |s: &mut State, tx: &mut Tx| choose(s, i, tx)),
        );
    }
    let title = picker.mode.title();
    let input = field(&picker.input, FIND, title, &format!("{title}…"), t)
        .on_edit_opt(|s: &mut State| s.editor.pane.picker.as_mut().map(|p| &mut p.input))
        .on_input_change(filter);
    let body = if show_preview {
        row()
            .w_full()
            .gap(8.)
            .min_h(0.)
            .child(list)
            .child(preview_pane(picker, t))
    } else {
        list
    };
    let max_w = if show_preview { 960. } else { 600. };
    let mut dialog = col()
        .key("editor-picker")
        .label(title)
        .role("dialog")
        .modal_tx(true, dismiss)
        .on_key_preview(key)
        .w((width - 32.).clamp(240., max_w))
        .padding(8.)
        .gap(6.)
        .shrink()
        .min_h(0.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .radius(14.)
        .child(row().w_full().child(input))
        .child(body);
    if picker.accepts_paths() && !picker.leave_input.is_empty() {
        let tip = if picker.marked.visual() {
            format!(
                "VISUAL · {} files    y copy paths    Esc clear",
                picker.marked.marked.len()
            )
        } else {
            format!(
                "{} results    j k move    v select    y copy paths    / search",
                picker.leave_input
            )
        };
        dialog = dialog.child(
            label(tip, 12., 500., t.muted)
                .key("editor-results-keys")
                .px(6.)
                .wrap(),
        );
    }
    col()
        .key("editor-picker-shade")
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .items_center()
        .pt(72.)
        .pb(30.)
        .fill(c(0x000000).alpha(0.64))
        .child(dialog)
}

#[cfg(test)]
mod tests {
    use super::fuzzy_score;

    #[test]
    fn fuzzy_ranks_basename_and_word_boundaries_higher() {
        let direct = fuzzy_score("prototypes/rune/src/terminal.rs", "termrs").unwrap();
        let noisy = fuzzy_score("docs/archive/t_e_r_m_notes/readme.rs", "termrs").unwrap();
        assert!(direct > noisy, "expected {direct} > {noisy}");
        assert!(fuzzy_score("src/terminal/config.rs", "term cfg").is_some());
        assert!(fuzzy_score("src/terminal/config.rs", "xyz").is_none());
    }
}
