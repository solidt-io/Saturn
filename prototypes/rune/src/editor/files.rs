use super::*;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Files {
    pub(super) visible: bool,
    pub(super) cursor: String,
    folders: HashMap<String, Vec<String>>,
    expanded: HashSet<String>,
    pending: HashSet<String>,
    generation: u64,
}

impl Files {
    fn rows(&self) -> Vec<&str> {
        fn visit<'a>(tree: &'a Files, dir: &str, rows: &mut Vec<&'a str>) {
            if let Some(entries) = tree.folders.get(dir) {
                for path in entries {
                    rows.push(path);
                    if let Some(sub) = path.strip_suffix('/')
                        && tree.expanded.contains(sub)
                    {
                        visit(tree, sub, rows);
                    }
                }
            }
        }
        let mut rows = Vec::new();
        visit(self, "", &mut rows);
        rows
    }

    fn move_to(&mut self, path: String, tx: &mut Tx) {
        tx.scroll_into_view(format!("editor-file-{path}"));
        self.cursor = path;
    }
}

fn load(s: &mut State, dir: String, tx: &mut Tx) {
    let files = &mut s.editor.pane.files;
    if !files.pending.insert(dir.clone()) {
        return;
    }
    let generation = files.generation;
    request(
        s,
        "editor.list",
        json!({"path":dir}),
        tx,
        move |pane, result, live, tx| {
            let files = &mut pane.files;
            if generation != files.generation {
                return;
            }
            files.pending.remove(&dir);
            match result {
                Err(error) => pane.error = Some(error),
                Ok(data) => {
                    let entries = data
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|entry| {
                            let name = entry["name"].as_str()?;
                            if matches!(name, "" | "." | "..") || name.contains('/') {
                                return None;
                            }
                            let mut path = if dir.is_empty() {
                                name.to_string()
                            } else {
                                format!("{dir}/{name}")
                            };
                            if entry["directory"].as_bool()? {
                                path.push('/');
                            }
                            Some(path)
                        })
                        .collect();
                    files.folders.insert(dir, entries);
                    if files.pending.is_empty() {
                        let rows = files.rows();
                        if !rows.contains(&files.cursor.as_str()) {
                            files.cursor = rows.first().copied().unwrap_or_default().into();
                        }
                        if live {
                            files.move_to(files.cursor.clone(), tx);
                        }
                    }
                }
            }
        },
    );
}

pub(super) fn refresh(s: &mut State, tx: &mut Tx) {
    let pane = &mut s.editor.pane;
    pane.files.generation += 1;
    pane.files.pending.clear();
    pane.error = None;
    load(s, String::new(), tx);
    for dir in s.editor.pane.files.expanded.clone() {
        load(s, dir, tx);
    }
}

pub(super) fn reveal(s: &mut State, path: &str, tx: &mut Tx) {
    if !s.editor.pane.files.visible {
        return;
    }
    for (end, _) in path.match_indices('/') {
        let dir = &path[..end];
        if dir.is_empty() || dir.split('/').any(|p| p == "..") {
            continue;
        }
        let files = &mut s.editor.pane.files;
        files.expanded.insert(dir.to_string());
        if !files.folders.contains_key(dir) {
            load(s, dir.to_owned(), tx);
        }
    }
    s.editor.pane.files.move_to(path.to_owned(), tx);
}

pub(super) fn toggle(s: &mut State, visible: bool, tx: &mut Tx) {
    s.editor.pane.files.visible = visible;
    if visible {
        if !s.editor.pane.files.folders.contains_key("") {
            load(s, String::new(), tx);
        }
        if let Some(path) = s.editor.pane.current().map(|b| b.path.clone()) {
            reveal(s, &path, tx);
        }
        tx.focus(FILES, false);
    } else {
        s.editor.pane.focus(tx);
    }
}

fn activate(s: &mut State, path: String, tx: &mut Tx) {
    let files = &mut s.editor.pane.files;
    files.move_to(path.clone(), tx);
    if let Some(dir) = path.strip_suffix('/') {
        tx.focus(FILES, false);
        if !files.expanded.remove(dir) {
            files.expanded.insert(dir.to_owned());
            load(s, dir.to_owned(), tx);
        }
    } else {
        open_file(s, path, None, true, tx);
    }
}

pub(super) fn key(s: &mut State, key: &str, tx: &mut Tx) -> bool {
    let files = &mut s.editor.pane.files;
    let path = files.cursor.clone();
    let dir = path.trim_end_matches('/');
    let open = path.ends_with('/') && files.expanded.contains(dir);
    let rows = files.rows();
    let index = rows.iter().position(|&p| p == path).unwrap_or_default();
    let target = match key {
        "down" | "j" => rows.get(index + 1),
        "up" | "k" => rows.get(index.saturating_sub(1)),
        "g" | "home" => rows.first(),
        "G" | "end" => rows.last(),
        "right" | "l" if open => rows.get(index + 1).filter(|next| next.starts_with(&path)),
        "left" | "h" if !open => {
            if let Some((parent, _)) = dir.rsplit_once('/') {
                files.move_to(format!("{parent}/"), tx);
            }
            return true;
        }
        _ => {
            match key {
                "right" | "l" | "left" | "h" | "enter" | "o" => activate(s, path, tx),
                "escape" => {
                    if s.editor.pane.current().is_some() {
                        s.editor.pane.focus(tx);
                    } else {
                        tx.focus(HOST, false);
                    }
                }
                "q" => toggle(s, false, tx),
                "R" => refresh(s, tx),
                "/" => picker::show(s, Pick::Files, "", tx),
                _ => return false,
            }
            return true;
        }
    };
    if let Some(row) = target {
        files.move_to(row.to_string(), tx);
    }
    true
}

pub(super) fn tree(p: &Pane, t: &Appearance) -> El {
    let width = if p.width > 0. {
        (p.width * 0.3).clamp(125., 255.)
    } else {
        255.
    };
    let controls = row()
        .w_full()
        .h(36.)
        .center_y()
        .pl(8.)
        .pr(3.)
        .gap(2.)
        .border_sides([0., 0., 1., 0.], c(t.divider))
        .child(label("Files", 12., 700., t.muted))
        .child(spring())
        .child(
            tool("find", "search", "Find files", 14., t)
                .size(24., 24.)
                .on_press(|s: &mut State, tx: &mut Tx| picker::show(s, Pick::Files, "", tx)),
        )
        .child(
            tool("refresh", "refresh", "Refresh files", 14., t)
                .size(24., 24.)
                .on_press(refresh),
        )
        .child(
            tool("hide", "x", "Hide files", 14., t)
                .size(24., 24.)
                .on_press(|s: &mut State, tx: &mut Tx| toggle(s, false, tx)),
        );
    let mut list = col()
        .key(FILES)
        .label("Files")
        .role("tree")
        .focusable(true)
        .w_full()
        .grow(1.)
        .shrink()
        .min_h(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .py(4.);
    let rows = p.files.rows();
    if rows.is_empty() {
        list = list.child(label(
            if p.files.pending.is_empty() {
                "Empty folder"
            } else {
                "Loading…"
            },
            12.,
            400.,
            t.dim,
        ));
    }
    for path in rows {
        let dir = path.ends_with('/');
        let name = path.trim_end_matches('/');
        let level = name.matches('/').count();
        let expanded = p.files.expanded.contains(name);
        let selected = p.current().is_some_and(|tab| tab.path == path);
        let mut item = row()
            .key(format!("editor-file-{path}"))
            .label(name.to_string())
            .role("treeitem")
            .w_full()
            .h(28.)
            .gap(6.)
            .center_y()
            .radius(6.)
            .hover(c(t.hover))
            .pl(6. + 14. * level as f32)
            .pr(7.);
        if selected {
            item = item.fill(c(t.selected));
        }
        if p.files.cursor == path {
            item = item.border(1., c(t.border));
        }
        let target = path.to_string();
        list = list.child(
            item.child(if dir {
                icon(if expanded { "chev-d" } else { "chev-r" }, 12., t.accent)
            } else {
                el().w(12.)
            })
            .child(icon(
                if dir { "folder" } else { "doc" },
                14.,
                if dir { t.accent } else { t.muted },
            ))
            .child(
                label(
                    name.rsplit('/').next().unwrap_or_default(),
                    12.,
                    400.,
                    if selected { t.text } else { t.muted },
                )
                .shrink()
                .ellipsis("…"),
            )
            .on_press(move |s: &mut State, tx: &mut Tx| activate(s, target.clone(), tx)),
        );
    }
    col()
        .key("file-browser")
        .w(width)
        .h_full()
        .padding(4.)
        .fill(c(t.side))
        .border_sides([0., 1., 0., 0.], c(t.divider))
        .child(controls)
        .child(list)
}
