use super::*;
#[path = "ui/prompts.rs"]
mod prompts;

fn date(updated: i64) -> String {
    chrono::DateTime::from_timestamp_millis(updated)
        .map(|date| date.format("%d %b %Y · %H:%M UTC").to_string())
        .unwrap_or_default()
}

pub(super) fn visible(d: &Library) -> Vec<(&Entry, usize, bool)> {
    if d.results.is_some() || d.filter.is_some() {
        return d
            .results
            .as_ref()
            .unwrap_or(&d.index)
            .iter()
            .filter(|item| d.filter.is_none() || item.task == d.filter)
            .map(|p| (p, 0, false))
            .collect();
    }
    let mut groups = HashMap::<Option<u64>, Vec<&Entry>>::new();
    for entry in &d.index {
        groups.entry(entry.parent).or_default().push(entry);
    }
    let mut pending = groups
        .remove(&None)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .map(|entry| (entry, 0usize))
        .collect::<Vec<_>>();
    let mut rows = Vec::new();
    while let Some((entry, depth)) = pending.pop() {
        let children = groups.remove(&Some(entry.id)).unwrap_or_default();
        rows.push((entry, depth, !children.is_empty()));
        if !d.folded.contains(&entry.id) {
            pending.extend(children.into_iter().rev().map(|child| (child, depth + 1)));
        }
    }
    rows
}

fn index(s: &State, d: &Library, narrow: bool) -> El {
    let t = &s.theme;
    let mut sidebar = col()
        .key("docs-index")
        .role("navigation")
        .label("Documents")
        .w(238.)
        .h_full()
        .gap(8.)
        .padding(10.)
        .fill(c(t.side).alpha(0.52))
        .border_sides([0., 1., 0., 0.], c(t.divider));
    if narrow {
        let controls = line()
            .w_full()
            .child(
                tool(t, "doc-back", "back", "Back to tasks")
                    .on_press(|s: &mut State, tx: &mut Tx| navigate(s, Target::Back(None), tx)),
            )
            .child(flex(label("Documents", 14., 600., t.text)))
            .child(tool(t, "doc-refresh", "refresh", "Refresh documents").on_press(refresh));
        sidebar = sidebar.w_full().child(controls);
        if let Some(error) = &d.error {
            sidebar = sidebar.child(label(error, 12., 500., t.error).wrap());
        }
    }
    let mut find = line().w_full().gap(3.).child(flex(
        input(t, "doc-search", "Search titles and text", &d.search, |s| {
            &mut current(s).search
        })
        .on_submit(keyboard::submit_search)
        .on_input_change(schedule_search),
    ));
    if !d.search.text.is_empty() {
        find = find.child(
            tool(t, "doc-search-clear", "x", "Clear search")
                .on_press(|s: &mut State| current(s).reset_search()),
        );
    }
    sidebar = sidebar
        .child(
            line()
                .w_full()
                .gap(5.)
                .child(flex(primary(t, "doc-new", "plus", "New page").on_press(
                    |s: &mut State, tx: &mut Tx| navigate(s, Target::Create(Page::default()), tx),
                )))
                .child(
                    button(t, "doc-templates", "Templates", false)
                        .on_press(|s: &mut State| current(s).dialog = Some(Dialog::Template)),
                ),
        )
        .child(find.child(tool(t, "doc-search-go", "search", "Search documents").on_press(search)));
    if let Some(task) = &d.filter {
        sidebar = sidebar.child(
            line()
                .w_full()
                .gap(2.)
                .child(flex(hint(t, &format!("Linked · {task}"))))
                .child(
                    tool(t, "doc-unfilter", "x", "Show all pages")
                        .on_press(|s: &mut State| current(s).filter = None),
                ),
        );
    }
    let mut list = scroll("docs-tree").gap(3.).role("tree");
    let rows = visible(d);
    if rows.is_empty() {
        list = list.child(note(
            t,
            if d.pending.is_some() {
                "Looking up pages…"
            } else {
                "No matching pages"
            },
        ));
    }
    for (entry, depth, children) in rows {
        let id = entry.id;
        let selected = d.page.as_ref().is_some_and(|p| p.id == id);
        let mut row = line()
            .key(format!("doc-row-{id}"))
            .w_full()
            .gap(2.)
            .pl(depth.min(6) as f32 * 11.);
        row = row.child(if children {
            tool(
                t,
                format!("doc-fold-{id}"),
                if d.folded.contains(&id) {
                    "chev-r"
                } else {
                    "chev-d"
                },
                "Toggle children",
            )
            .size(20., 24.)
            .on_press(move |s: &mut State| {
                let folded = &mut current(s).folded;
                if !folded.remove(&id) {
                    folded.insert(id);
                }
            })
        } else {
            el().w(20.).center().child(icon("wiki", 14., t.dim))
        });
        list = list.child(
            row.child(flex(
                button(t, format!("doc-open-{id}"), &entry.revision.title, selected)
                    .role("treeitem")
                    .radius(7.)
                    .px(6.)
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        navigate(s, Target::Read(id, None), tx)
                    }),
            )),
        );
    }
    sidebar = sidebar.child(list).child(rule(t)).child(
        button(t, "doc-import", "Import Markdown", false)
            .on_press(|s: &mut State, tx: &mut Tx| navigate(s, Target::Import, tx)),
    );
    if narrow && d.page.is_some() {
        sidebar = sidebar.child(
            button(t, "doc-hide-tree", "Back to page", false)
                .on_press(|s: &mut State| current(s).sidebar = false),
        );
    }
    sidebar
}

fn revisions(s: &State, d: &Library) -> El {
    let t = &s.theme;
    let mut versions = col()
        .key("doc-versions")
        .w_full()
        .max_h(172.)
        .gap(5.)
        .padding(8.)
        .scroll(ScrollSpec::default())
        .fill(c(t.side))
        .radius(9.);
    if let Some(page) = &d.page {
        let id = page.id;
        for revision in &d.history {
            let version = revision.version;
            let name = format!(
                "v{version} · {} · {} · {}",
                revision.author.as_deref().unwrap_or("Local"),
                date(revision.updated),
                revision.title
            );
            versions = versions.child(
                button(
                    t,
                    format!("doc-version-{version}"),
                    &name,
                    page.version == version,
                )
                .w_full()
                .radius(7.)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    navigate(s, Target::Read(id, Some(version)), tx)
                }),
            );
        }
    }
    versions
}

fn preview(s: &State, d: &Library) -> El {
    let t = &s.theme;
    // Limit layout work for pasted documents with hundreds of thousands
    // of tiny Markdown blocks. The editor and export keep the full text.
    let source = &d.body.text;
    let end = source.floor_char_boundary(source.len().min(64 * 1024));
    let end = source[..end]
        .match_indices('\n')
        .nth(999)
        .map_or(end, |(n, _)| n);
    let mut result = scroll("docs-preview")
        .padding(14.)
        .gap(9.)
        .child(crate::chat::markdown(
            &source[..end],
            &format!("docs-preview-markdown-{}",d.page.as_ref().map_or(0,|p|p.id)),
            s,
        ));
    if end < source.len() {
        result = result.child(note(
            t,
            "Preview shortened. Edit or export to read the full text.",
        ));
    }
    result
}

fn formatting(s: &State, narrow: bool) -> El {
    let t = &s.theme;
    let tools = row().w_full().key("doc-format").gap(3.);
    let mut tools = if narrow {
        tools.flex_wrap()
    } else {
        tools.scroll_x()
    };
    for (key, name, before, after, fill) in [
        ("heading", "H2", "## ", "", "Heading"),
        ("bold", "B", "**", "**", "bold text"),
        ("italic", "I", "*", "*", "italic text"),
        ("list", "• List", "- ", "", "Item"),
        ("task", "Task", "- [ ] ", "", "Task"),
        ("quote", "Quote", "> ", "", "Quote"),
        ("code", "Code", "\u{60}", "\u{60}", "code"),
        (
            "block",
            "{ }",
            "\n\u{60}\u{60}\u{60}\n",
            "\n\u{60}\u{60}\u{60}\n",
            "code",
        ),
        ("link", "Link", "[", "](https://)", "Link text"),
        (
            "table",
            "Table",
            "\n| ",
            " | Notes |\n| --- | --- |\n| Item | Details |\n",
            "Name",
        ),
    ] {
        tools = tools.child(
            button(t, format!("doc-fmt-{key}"), name, false)
                .px(8.)
                .radius(6.)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    format_selection(s, tx, before, after, fill);
                }),
        );
    }
    tools.child(
        button(t, "doc-link-page", "Link page", false)
            .on_press(|s: &mut State| current(s).dialog = Some(Dialog::Link)),
    )
}

fn editing(s: &State, d: &Library, narrow: bool) -> El {
    let t = &s.theme;
    let mut actions = line().w_full().flex_wrap();
    for (key, title, mode) in [
        ("write", "Write", Mode::Write),
        ("split", "Split", Mode::Split),
        ("preview", "Preview", Mode::Preview),
    ] {
        if mode == Mode::Split && narrow {
            continue;
        }
        let active = mode == d.mode || narrow && mode == Mode::Write && d.mode == Mode::Split;
        actions = actions.child(button(t, format!("doc-{key}"), title, active).on_press(
            move |s: &mut State| {
                current(s).mode = match key {
                    "write" => Mode::Write,
                    "split" => Mode::Split,
                    _ => Mode::Preview,
                };
            },
        ));
    }
    actions = actions.child(spring());
    if d.conflict {
        actions = actions.child(
            button(t, "doc-copy", "Save a copy", true)
                .on_press(|s: &mut State, tx: &mut Tx| save(s, true, tx)),
        );
    }
    actions = actions.child(
        primary(t, "doc-save", "check", "Save")
            .on_press(|s: &mut State, tx: &mut Tx| save(s, false, tx)),
    );
    let parent = d
        .parent
        .and_then(|id| d.index.iter().find(|p| p.id == id))
        .map_or("No parent", |e| &e.revision.title);
    let tasks = tasks(s);
    let task = d
        .task
        .as_ref()
        .map(|id| {
            tasks
                .iter()
                .find(|(key, _)| key == id)
                .map_or(id.as_str(), |(_, name)| name.as_str())
        })
        .unwrap_or("No linked task");
    let mut body = flex(col().w_full().gap(8.))
        .child(
            input(t, "doc-title", "Page title", &d.title, |s| {
                &mut current(s).title
            })
            .w_full(),
        )
        .child(
            line()
                .w_full()
                .child(flex(
                    button(t, "doc-parent", parent, d.parent.is_some())
                        .on_press(|s: &mut State| current(s).dialog = Some(Dialog::Parent)),
                ))
                .child(flex(
                    button(t, "doc-task", task, d.task.is_some())
                        .on_press(|s: &mut State| current(s).dialog = Some(Dialog::Task)),
                )),
        )
        .child(actions);
    if d.mode == Mode::Preview {
        return body.child(preview(s, d));
    }
    let editor = flex(
        area(t, "doc-body", "Write Markdown…", &d.body, |s| {
            &mut current(s).body
        })
        .h(0.)
        .w_full(),
    );
    let count = d.body.text.split_whitespace().count();
    let words = if count == 1 { "word" } else { "words" };
    let editor = flex(col().gap(4.))
        .child(editor)
        .child(hint(t, &format!("Markdown · {count} {words} · Draft")));
    body = body.child(formatting(s, narrow));
    if d.mode == Mode::Split && !narrow {
        body.child(
            flex(row().w_full().gap(8.))
                .child(editor.w(0.))
                .child(preview(s, d).w(0.)),
        )
    } else {
        body.child(editor)
    }
}

fn reading(s: &State, d: &Library, page: &Page) -> El {
    let t = &s.theme;
    let mut body = flex(col().w_full().gap(8.)).child(label(&page.title, 23., 700., t.text).wrap());
    let mut actions = line().w_full().flex_wrap();
    if let Some(parent) = page.parent
        && let Some(entry) = d.index.iter().find(|e| e.id == parent)
    {
        actions = actions.child(
            button(
                t,
                "doc-ancestor",
                &format!("↑ {}", entry.revision.title),
                false,
            )
            .max_w_frac(0.36)
            .on_press(move |s: &mut State, tx: &mut Tx| open_link(s, parent, tx)),
        );
    }
    if let Some(task) = &page.task {
        let key = task.clone();
        let name = tasks(s)
            .into_iter()
            .find(|(k, _)| k == task)
            .map_or_else(|| task.to_owned(), |(_, v)| v);
        actions = actions.child(
            button(t, "doc-linked-task", &name, true)
                .max_w_frac(0.5)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    navigate(s, Target::Back(Some(key.clone())), tx)
                }),
        );
    }
    if let Some(info) = d.history.iter().find(|r| r.version == page.version) {
        actions = actions.child(hint(
            t,
            &format!(
                "v{} · {} · {}",
                page.version,
                info.author.as_deref().unwrap_or("Local"),
                date(info.updated)
            ),
        ));
    }
    body = body.child(actions);
    if d.historical() {
        body = body.child(
            line()
                .w_full()
                .flex_wrap()
                .child(note(
                    t,
                    "Viewing an older revision. Restoring keeps the current parent.",
                ))
                .child(primary(t, "doc-restore", "check", "Restore as draft").on_press(restore)),
        );
    } else {
        let id = page.id;
        body = body.child(
            line()
                .w_full()
                .flex_wrap()
                .child(primary(t, "doc-edit", "pencil", "Edit").on_press(
                    |s: &mut State, tx: &mut Tx| {
                        current(s).mode = Mode::Write;
                        tx.focus("doc-body", false);
                    },
                ))
                .child(button(t, "doc-child", "New child", false).on_press(
                    move |s: &mut State, tx: &mut Tx| {
                        navigate(
                            s,
                            Target::Create(Page {
                                parent: Some(id),
                                ..Page::default()
                            }),
                            tx,
                        )
                    },
                ))
                .child(
                    button(t, "doc-delete", "Delete", false)
                        .on_press(|s: &mut State| current(s).dialog = Some(Dialog::Delete)),
                ),
        );
    }
    body.child(rule(t)).child(preview(s, d))
}

pub(in crate::pages) fn render(s: &State, narrow: bool, toolbar: Option<El>) -> El {
    let t = &s.theme;
    let Some(d) = library(s) else {
        return note(t, "Loading documents…");
    };
    let mut root = flex(row().w_full());
    let show_tree = !narrow || d.sidebar || d.page.is_none();
    if show_tree {
        root = root.child(index(s, d, narrow));
    }
    let mut main = flex(col().key("doc-main").h_full().padding(13.).gap(9.));
    if let Some(error) = &d.error {
        main = main.child(label(error, 12., 500., t.error).key("doc-error").wrap());
    }
    if d.conflict {
        main = main.child(
            label(
                "Your draft is still here. Save a copy or refresh to open the server version.",
                12.,
                500.,
                t.waiting,
            )
            .key("doc-conflict")
            .wrap(),
        );
    }
    let mut controls = line().key("doc-controls").w_full().flex_wrap().child(
        tool(t, "doc-back", "back", "Back to tasks")
            .on_press(|s: &mut State, tx: &mut Tx| navigate(s, Target::Back(None), tx)),
    );
    if narrow {
        controls = controls.child(
            button(t, "doc-tree", "Pages", d.sidebar)
                .on_press(|s: &mut State| current(s).sidebar = true),
        );
    }
    controls =
        controls.child(tool(t, "doc-refresh", "refresh", "Refresh documents").on_press(refresh));
    if let Some(page) = &d.page {
        let control = |key: &str, glyph: &str, name: &str, on: bool| {
            if narrow {
                let item = tool(t, key.to_owned(), glyph, name).h(32.);
                if on { item.fill(c(t.selected)) } else { item }
            } else {
                button(t, key.to_owned(), name, on)
            }
        };
        if page.id != 0 {
            let id = page.id;
            let link = match Scope::current(s) {
                Scope::Shared(Some(origin)) => {
                    format!("{}/#page-{id}", origin.trim_end_matches('/'))
                }
                _ => format!("#page-{id}"),
            };
            controls = controls
                .child(
                    control("doc-history", "history", "History", d.revisions)
                        .on_press(|s: &mut State| current(s).revisions ^= true),
                )
                .child(
                    control("doc-copy-link", "link", "Copy link", false).on_press(
                        move |s: &mut State, tx: &mut Tx| {
                            tx.copy(&link);
                            s.notice = Some("Copied the page link.".into());
                        },
                    ),
                );
        }
        controls = controls
            .child(control("doc-export", "down", "Export", false).on_press(
                |s: &mut State, tx: &mut Tx| {
                    let d = current(s);
                    d.path.clear();
                    d.dialog = Some(Dialog::Export);
                    #[cfg(not(target_arch = "wasm32"))]
                    tx.focus("doc-path", false);
                    #[cfg(target_arch = "wasm32")]
                    tx.focus("doc-transfer", false);
                },
            ))
            .child(spring())
            .child(
                control("doc-cancel", "x", "Close", false)
                    .on_press(|s: &mut State, tx: &mut Tx| navigate(s, Target::Close, tx)),
            );
        main = main.child(controls);
        if d.revisions {
            main = main.child(revisions(s, d));
        }
        if let Some(toolbar) = toolbar {
            main = main.child(toolbar);
        }
        main = main.child(if d.mode == Mode::Read {
            reading(s, d, page).key("doc-reader")
        } else {
            editing(s, d, narrow).key("doc-editor")
        });
    } else {
        main = main.child(controls).child(
            flex(col().key("doc-empty").w_full().gap(10.).center())
                .child(icon("wiki", 30., t.accent))
                .child(label(
                    if d.filter.is_some() {
                        "Linked documents"
                    } else {
                        "Documents"
                    },
                    22.,
                    600.,
                    t.text,
                ))
                .child(note(
                    t,
                    "Open a page, start from a template or import Markdown.",
                ))
                .child(primary(t, "doc-start", "plus", "New page").on_press(
                    |s: &mut State, tx: &mut Tx| navigate(s, Target::Create(Page::default()), tx),
                )),
        );
    }
    if !narrow || !show_tree {
        root = root.child(main);
    }
    if d.pending_write {
        root = root.inert().opacity(0.75);
    }
    if let Some(prompt) = prompts::render(s, d) {
        root = root.child(prompt);
    }
    root
}
