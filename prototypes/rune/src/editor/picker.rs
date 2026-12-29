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
}

struct Hit {
    label: String,
    path: String,
    line: Option<usize>,
    choice: Option<usize>,
}

pub(super) struct Picker {
    mode: Pick,
    input: TextEdit,
    source: Vec<String>,
    choices: Vec<language::Choice>,
    index: usize,
    hits: Vec<Hit>,
    hint: String,
    due: Option<f64>,
}

impl Picker {
    fn filter(&mut self, path: &str, tx: &mut Tx) {
        self.index = 0;
        tx.scroll_to_instant("editor-results", 0., 0.);
        let query = self.input.text.to_lowercase();
        if self.mode == Pick::Grep {
            self.hits.clear();
            self.due = None;
            if query.trim().is_empty() {
                self.hint = "Type to search the working copy".into();
                return;
            }
            self.hint = "Searching…".into();
            let at = tx.clock() + 0.16;
            self.due = Some(at);
            tx.wake_at(at);
            return;
        }
        let words: Vec<_> = query.split_whitespace().collect();
        self.hits = self
            .source
            .iter()
            .enumerate()
            .filter_map(|(i, name)| {
                let key = name.to_lowercase();
                if !words.iter().all(|word| key.contains(word)) {
                    return None;
                }
                Some(if self.mode == Pick::Lines {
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
                })
            })
            .take(150)
            .collect();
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
        hint: "No matches".into(),
        due: None,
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

/// Debounce remote grep and reject late results from an old query or picker.
pub fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(picker) = s.editor.pane.picker.as_mut() else {
        return false;
    };
    let Some(due) = picker.due else {
        return false;
    };
    if now < due {
        tx.wake_at(due);
        return false;
    }
    picker.due = None;
    let id = picker.input.model_id();
    let revision = picker.input.content_revision();
    let query = picker.input.text.clone();
    request(
        s,
        "editor.search",
        json!({"query":query}),
        tx,
        move |p, result, _, _| {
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
                }
            }
        },
    );
    true
}

fn dismiss(s: &mut State, tx: &mut Tx) {
    s.editor.pane.picker = None;
    s.editor.pane.focus(tx);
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
    dismiss(s, tx);
    open_file(s, path, line, true, tx);
}

fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(picker) = &mut s.editor.pane.picker else {
        return false;
    };
    let len = picker.hits.len();
    let i = picker.index;
    match event.key {
        Key::Escape => dismiss(s, tx),
        Key::Enter => choose(s, i, tx),
        Key::Up | Key::Down | Key::Command('n' | 'p') if len > 0 => {
            picker.index = if matches!(event.key, Key::Up | Key::Command('p')) {
                (i + len - 1) % len
            } else {
                (i + 1) % len
            };
            tx.scroll_into_view(format!("editor-hit-{}", picker.index));
        }
        _ => return false,
    }
    true
}

pub(super) fn dialog(picker: &Picker, width: f32, t: &Appearance) -> El {
    let mut list = col()
        .key("editor-results")
        .role("listbox")
        .w_full()
        .max_h(430.)
        .shrink()
        .min_h(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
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
    let dialog = col()
        .key("editor-picker")
        .label(title)
        .role("dialog")
        .modal_tx(true, dismiss)
        .on_key_preview(key)
        .w((width - 32.).clamp(200., 600.))
        .padding(8.)
        .gap(6.)
        .shrink()
        .min_h(0.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .radius(14.)
        .child(row().w_full().child(input))
        .child(list);
    col()
        .key("editor-picker-shade")
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .items_center()
        .pt(72.)
        .pb(30.)
        .fill(c(0x000000).alpha(0.64))
        .child(dialog)
}
