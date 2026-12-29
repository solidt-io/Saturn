use super::*;
use rune_kit_core::{CodeEditor, Kit};
use rune_ui::{CaretShape, CaretStyle, Color, TextHighlight};

pub(super) fn button(key: impl Into<String>, name: &str, t: &Appearance) -> El {
    row()
        .key(key.into())
        .label(name.to_string())
        .role("button")
        .focusable(true)
        .center()
        .h(30.)
        .px(12.)
        .radius(15.)
        .border(1., c(t.border))
        .fill(c(t.button))
        .hover(c(t.hover))
}

pub(super) fn tool(
    key: impl Into<String>,
    name: &str,
    title: &str,
    size: f32,
    t: &Appearance,
) -> El {
    row()
        .key(key.into())
        .label(title.to_owned())
        .role("button")
        .focusable(true)
        .center()
        .size(28., 28.)
        .radius(14.)
        .hover(c(t.hover))
        .child(icon(name, size, t.muted))
}

fn pill(key: &str, name: &str, t: &Appearance) -> El {
    button(key, name, t).child(label(name, 13., 500., t.text))
}

fn bar(t: &Appearance) -> El {
    row()
        .w_full()
        .center_y()
        .gap(6.)
        .padding(8.)
        .pb(9.)
        .border_sides([0., 0., 1., 0.], c(t.divider))
}

pub(super) fn field(
    input: &TextEdit,
    key: &str,
    name: &str,
    placeholder: &str,
    t: &Appearance,
) -> El {
    text_input(input, TextStyle::new(13., 400.).lh(19.))
        .key(key.to_string())
        .label(name.to_string())
        .placeholder(placeholder.to_owned(), c(t.dim))
        .single_line()
        .grow(1.)
        .shrink()
        .min_w(0.)
        .h(31.)
        .px(9.)
        .py(6.)
        .fill(c(t.background))
        .color(c(t.text))
        .radius(6.)
        .border(
            1.,
            if input.focused {
                c(t.accent)
            } else {
                Color::WHITE.alpha(0.18)
            },
        )
        .caret(c(t.text), c(0x3787dc).alpha(0.35))
}

fn toolbar(p: &Pane, t: &Appearance) -> El {
    bar(t)
        .child(
            button("editor-toggle", "Files", t)
                .gap(6.)
                .child(icon("folder", 14., t.text))
                .child(label("Files", 13., 500., t.text))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    files::toggle(s, !s.editor.pane.files.visible, tx)
                }),
        )
        .child(
            field(&p.path, PATH, "File path", "Open file…", t)
                .on_edit(|s: &mut State| &mut s.editor.pane.path)
                .on_submit(open_path),
        )
        .child(pill("editor-open", "Open", t).on_press(open_path))
        .child(
            tool("editor-find", "search", "Find file", 16., t)
                .on_press(|s: &mut State, tx: &mut Tx| picker::show(s, Pick::Files, "", tx)),
        )
}

fn strip(p: &Pane, t: &Appearance) -> El {
    let scroller = row()
        .key("editor-tabs")
        .role("tablist")
        .label("Open files")
        .w_full()
        .h(34.)
        .center_y()
        .gap(4.)
        .scroll_x()
        .px(8.)
        .py(4.)
        .fill(c(t.side));
    let mut tabs = row().h(26.).center_y().gap(4.);
    for (index, tab) in p.tabs.iter().enumerate() {
        let name = tab.path.rsplit('/').next().unwrap_or(&tab.path);
        let title = if tab.dirty() {
            format!("● {name}")
        } else {
            name.to_string()
        };
        let active = index == p.selected;
        let fg = if active { t.text } else { t.muted };
        let mut item = row()
            .key(format!("editor-tab-{index}"))
            .center_y()
            .h(26.)
            .radius(5.)
            .hover(c(t.hover));
        if active {
            item = item
                .fill(Color::WHITE.alpha(0.055))
                .border_sides([2., 0., 0., 0.], c(t.working));
        }
        let path = tab.path.clone();
        let body = row()
            .key("select")
            .label(path.clone())
            .role("tab")
            .focusable(true)
            .h_full()
            .center_y()
            .px(10.)
            .child(label(title, 12., 400., fg).max_w(185.).ellipsis("…"))
            .on_press(move |s: &mut State, tx: &mut Tx| open_file(s, path.clone(), None, true, tx));
        let close = row()
            .key("close")
            .label(format!("Close {}", tab.path))
            .role("button")
            .focusable(true)
            .size(22., 22.)
            .mr(2.)
            .center()
            .hover(c(t.hover))
            .radius(11.)
            .child(label("×", 15., 400., fg))
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.editor.pane.close(index, false, true, tx)
            });
        tabs = tabs.child(item.child(body).child(close));
    }
    scroller.child(tabs)
}

fn actions(p: &Pane, tab: &Buffer, t: &Appearance, query: bool, review: bool) -> El {
    let title = format!(
        "{}{} · {}",
        if tab.dirty() { "● " } else { "" },
        tab.path,
        tab.location()
    );
    let mut controls = bar(t).pt(7.).pb(10.).flex_wrap().child(
        label(title, 13., 400., t.text)
            .grow(1.)
            .shrink()
            .min_w(0.)
            .ellipsis("…"),
    );
    if query && (tab.path.to_ascii_lowercase().ends_with(".sql") || p.database.visible) {
        controls = controls.child(pill("editor-run-query", "Run SQL", t).on_press(
            |s: &mut State, tx: &mut Tx| {
                action(s, "editor.runQuery", tx);
            },
        ));
    }
    if review {
        controls=controls.child(pill("editor-pr","Review",t).on_press(|s:&mut State,tx:&mut Tx|s.dispatch("review.workspace",tx)));
    }
    if p.chat {
        for (name, action) in [
            ("Ask in side chat", Leader::Side),
            ("Comment", Leader::Comment),
            ("Add to chat", Leader::Add),
        ] {
            controls = controls.child(
                pill(name, name, t)
                    .on_press(move |s: &mut State, tx: &mut Tx| annotate(s, action, tx)),
            );
        }
    }
    if tab.dirty() || tab.disk.warning().is_some() {
        let title = if tab.disk.unavailable.is_some() { "Retry" } else if tab.dirty() { "Compare" } else { "Reload" };
        controls=controls.child(pill("editor-reload",title,t).on_press(|s:&mut State,tx:&mut Tx|{
            action(s,"editor.reload",tx);
        }));
    }
    let save_button = pill("editor-save", "Save", t)
        .fill(c(t.selected))
        .border(1., c(t.space).alpha(0.32));
    controls.child(if tab.dirty() && !p.busy && !tab.disk.queued && tab.disk.warning().is_none() {
        save_button.on_press(|s: &mut State, tx: &mut Tx| save(s, false, tx))
    } else {
        save_button.opacity(0.5).focusable(false)
    })
}

fn code(tab: &Buffer, secondary: bool, height: f32, t: &Appearance) -> El {
    let (text, vim) = if secondary == tab.doc.secondary {
        (&tab.text, &tab.vim)
    } else {
        let view = tab.doc.other.as_ref().expect("split view");
        (&view.text, &view.vim)
    };
    let mut kit = Kit::neutral(c(t.side).luminance() < 0.45);
    kit.c.text_base = c(t.text);
    kit.c.text_faint = c(t.muted);
    kit.c.layer_01 = c(t.side);
    kit.c.border_muted = c(t.divider);
    kit.c.hover = Color::WHITE.alpha(0.05);
    let digits = motion::line_count(text).to_string().len().max(2);
    let gutter = (digits as f32 * t.code_font * 0.602).ceil() + 19.;
    let mut editor = CodeEditor::new(text)
        .key(if secondary { SECONDARY } else { CODE })
        .label(format!("Text of {}", tab.path))
        .plain()
        .height(height)
        .gutter_width(gutter)
        .padding(5.5, 3.)
        .style(
            TextStyle::new(t.code_font, 400.)
                .mono()
                .lh(t.code_font * 1.6),
        )
        .selection_color(c(0x3787dc).alpha(0.35))
        .reveal_caret_on_focus(true)
        .on_edit_opt(move |s: &mut State| {
            s.editor.pane.current_mut().and_then(|b| b.model(secondary))
        })
        .on_focus_change(move |s: &mut State, focused, _| {
            if focused && let Some(b) = s.editor.pane.current_mut() {
                b.activate(secondary);
            }
        })
        .on_change(move |s: &mut State, tx| {
            if let Some(b) = s.editor.pane.current_mut() {
                b.activate(secondary);
                if b.sync() {
                    b.group(true);
                }
                tx.request_poll();
            }
        });
    for (start, end, style) in tab.doc.marks.iter().chain(tab.doc.events.marks.values().flatten()) {
        let color = match style.as_str() {
            "error" => t.error,
            "note" => t.working,
            _ => t.accent,
        };
        editor = editor.text_highlight(TextHighlight::new(*start..*end, c(color).alpha(0.26)));
    }
    if let Some((_, language)) = tab.path.rsplit_once('.')
        && !matches!(language, "gitignore" | "ignore" | "txt")
    {
        editor = editor.language(language);
    }
    for issue in tab.issues().take(100) {
        let color = c(if issue.error { t.error } else { t.waiting });
        let mark = if issue.span.is_empty() {
            TextHighlight::caret(issue.span.start, color).caret_width(2.)
        } else {
            TextHighlight::new(issue.span.clone(), color.alpha(0.20))
        };
        editor = editor.text_highlight(mark);
    }
    if vim.block() {
        let color = c(0xff9696);
        editor = editor
            .caret_style(CaretStyle::new().shape(CaretShape::Block).ink(c(t.text)))
            .caret_color(color)
            .caret_blink(false);
        // Keep the normal-mode position visible when focus goes to the chat.
        if !text.focused && text.selected().is_empty() {
            let at = text.focus;
            let next = motion::step(text, at, true);
            let mark = if at == next || text.text[at..].starts_with('\n') {
                TextHighlight::caret(at, color).caret_width(t.code_font * 0.602)
            } else {
                TextHighlight::new(at..next, color)
                    .pad(0.)
                    .vpad(0.)
                    .radius(0.)
                    .color(c(t.text))
            };
            editor = editor.text_highlight(mark);
        }
    }
    editor.build(&kit)
}

fn views(tab: &Buffer, height: f32, t: &Appearance, width: f32) -> El {
    use rune_ui::{Cursor, Drag, Phase};
    if tab.doc.other.is_none() {
        return code(tab, false, height, t);
    }
    let fraction = tab.doc.split;
    let divider = el()
        .key("editor-view-divider")
        .label("Resize editor views")
        .role("separator")
        .w(4.)
        .h_full()
        .fill(c(t.divider))
        .hover(c(t.accent))
        .cursor(Cursor::ResizeColumn)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            if d.phase == Phase::Down {
                d.data = fraction;
            }
            if let Some(tab) = s.editor.pane.current_mut() {
                tab.doc.split = if d.clicks == 2 {
                    0.5
                } else {
                    (d.data + d.dx / width.max(1.)).clamp(0.15, 0.85)
                };
            }
            tx.instant();
        });
    let group = |side, grow| {
        col()
            .w(0.)
            .min_w(0.)
            .h_full()
            .grow(grow)
            .clip_rounded(0.)
            .child(code(tab, side, height, t).pin(Some(0.), Some(0.), Some(0.), Some(0.)))
    };
    row()
        .key("editor-groups")
        .w_full()
        .h_full()
        .child(group(false, fraction))
        .child(divider)
        .child(group(true, 1. - fraction))
}
fn status(p: &Pane, tab: &Buffer, t: &Appearance) -> El {
    let (mode, hint, color) = tab.vim.status(t);
    let mut bar = row()
        .key("vim-status")
        .w_full()
        .h(25.)
        .gap(10.)
        .pr(10.)
        .center_y()
        .fill(c(t.side))
        .border_sides([1., 0., 0., 0.], c(t.divider))
        .child(
            row()
                .key("editor-key-profile")
                .label("Switch modal or conventional editing")
                .role("button")
                .focusable(true)
                .preserve_focus_on_press(true)
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.editor.pane.toggle_keys();
                    s.editor.pane.focus(tx);
                })
                .min_w(68.)
                .h_full()
                .center()
                .px(12.)
                .fill(c(color).alpha(0.16))
                .border_sides([0., 0., 0., 3.], c(color))
                .child(
                    mono(mode, t.meta_font, color).font(TextStyle::new(t.meta_font, 700.).mono()),
                ),
        );
    if let Some(server) = p.language.status() {
        bar = bar.child(
            mono(server, t.meta_font, t.muted)
                .shrink()
                .ellipsis("…")
                .key("editor-language-status")
                .role("button")
                .label("Stop language server")
                .on_press(|s: &mut State, tx: &mut Tx| {
                    action(s, "editor.languageServer", tx);
                }),
        );
    }
    let count = tab.issues().count();
    if count > 0 {
        let current = tab
            .issues()
            .find(|issue| issue.span.start <= tab.text.focus && tab.text.focus <= issue.span.end);
        let title = if let Some(issue) = current {
            issue.message.clone()
        } else {
            format!("{count} problems")
        };
        bar = bar.child(
            label(title, t.meta_font, 500., t.error)
                .shrink()
                .ellipsis("…")
                .key("editor-problems")
                .role("button")
                .label("Show editor problems")
                .on_press(|s: &mut State, tx: &mut Tx| {
                    action(s, "editor.diagnostics", tx);
                }),
        );
    }
    bar.child(spring()).child(
        mono(hint, t.meta_font, t.dim)
            .shrink()
            .ellipsis("…")
            .key("editor-tools")
            .role("button")
            .label("Editor commands")
            .on_press(|s: &mut State, tx: &mut Tx| {
                action(s, "editor.commands", tx);
            }),
    )
}

fn empty(t: &Appearance) -> El {
    let mut content = col()
        .grow(1.)
        .w_full()
        .center()
        .gap(8.)
        .child(icon("doc", 30., t.muted))
        .child(label("Open a file", 15., 700., t.text).mb(8.));
    for (name, key, action) in [
        ("Find file", "Space S F", Leader::Files),
        ("Search in files", "Space S G", Leader::Grep),
        ("Focus files", "Ctrl H", Leader::FocusFiles),
        ("Toggle files", "Space E", Leader::Tree),
    ] {
        content = content.child(
            row()
                .key(name)
                .role("button")
                .focusable(true)
                .label(name)
                .w(227.)
                .h(31.)
                .center_y()
                .px(12.)
                .radius(7.)
                .hover(c(t.hover))
                .child(label(name, 13., 400., t.muted))
                .child(spring())
                .child(mono(key, 12., t.muted))
                .on_press(move |s: &mut State, tx: &mut Tx| vim::command(s, action, tx)),
        );
    }
    content
}

fn confirm_close(p: &Pane, index: usize, t: &Appearance) -> El {
    let cancel = |s: &mut State, tx: &mut Tx| {
        s.editor.pane.discard = None;
        s.editor.pane.focus(tx);
    };
    col()
        .key("discard-shade")
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .center()
        .fill(Color::BLACK.alpha(0.64))
        .child(
            col()
                .key("editor-discard")
                .role("dialog")
                .label("Discard unsaved changes?")
                .modal_tx(true, cancel)
                .w(305.)
                .max_w(p.width.max(280.))
                .gap(12.)
                .padding(18.)
                .fill(c(t.panel))
                .radius(14.)
                .border(1., c(t.border))
                .child(label("Discard unsaved changes?", 15., 700., t.text))
                .child(label(&p.tabs[index].path, 13., 400., t.muted).ellipsis("…"))
                .child(
                    row()
                        .w_full()
                        .gap(8.)
                        .child(spring())
                        .child(pill("editor-cancel-close", "Cancel", t).on_press(cancel))
                        .child(
                            button("confirm-discard", "Discard", t)
                                .child(label("Discard", 13., 500., t.error))
                                .on_press(move |s: &mut State, tx: &mut Tx| {
                                    s.editor.pane.close(index, true, true, tx)
                                }),
                        ),
                ),
        )
}

pub fn render(s: &State, cx: &mut Cx<State>) -> El {
    let p = &s.editor.pane;
    let t = &s.theme;
    let mut root = col()
        .key(HOST)
        .label("Session editor")
        .role("region")
        .focusable(true)
        .w_full()
        .h_full()
        .min_w(0.)
        .min_h(0.)
        .clip_rounded(0.)
        .fill(c(t.background))
        .on_key_preview(vim::key)
        .on_layout(|s: &mut State, [_, _, width, _]| s.editor.pane.width = width);
    if s.editor.owner.is_none() {
        return root;
    }
    root = root.child(toolbar(p, t));
    if let Some(error) = s
        .editor
        .scripts
        .as_ref()
        .and_then(|host| host.diagnostic.as_ref())
    {
        root = root.child(
            label(error, 12., 500., t.error)
                .key("editor-script-diagnostic")
                .w_full()
                .px(10.)
                .py(5.)
                .wrap(),
        );
    }
    if let Some(error) = &p.error
        && p.current().and_then(|b|b.disk.warning())!=Some(error.as_str()) {
        root = root.child(
            row()
                .key("editor-error")
                .role("button")
                .label("Dismiss error")
                .w_full()
                .fill(c(t.error_panel))
                .px(12.)
                .py(8.)
                .child(label(error, 13., 400., t.text).shrink().wrap())
                .on_press(|s: &mut State| s.editor.pane.error = None),
        );
    }
    let mut body = row()
        .w_full()
        .grow(1.)
        .shrink()
        .min_h(0.)
        .min_w(0.)
        .clip_rounded(0.);
    if p.files.visible {
        body = body.child(files::tree(p, t));
    }
    let mut content = col()
        .h_full()
        .grow(1.)
        .shrink()
        .min_h(0.)
        .min_w(0.)
        .clip_rounded(0.);
    if let Some((snippet, input)) = &p.comment {
        let hint = format!("Comment on {}", snippet.lines().next().unwrap_or_default());
        content = content.child(
            bar(t)
                .child(
                    field(input, COMMENT, "Comment", &hint, t)
                        .on_edit_opt(|s: &mut State| {
                            s.editor.pane.comment.as_mut().map(|(_, text)| text)
                        })
                        .on_submit(|s: &mut State, tx| finish_comment(s, true, tx)),
                )
                .child(
                    pill("editor-add", "Add", t)
                        .on_press(|s: &mut State, tx: &mut Tx| finish_comment(s, true, tx)),
                )
                .child(
                    pill("editor-cancel", "Cancel", t)
                        .on_press(|s: &mut State, tx: &mut Tx| finish_comment(s, false, tx)),
                ),
        );
    }
    if !p.notes.is_empty() {
        content = content.child(
            bar(t)
                .child(
                    pill(
                        "editor-notes",
                        &format!("Add {} comments to chat", p.notes.len()),
                        t,
                    )
                    .on_press(send_notes),
                )
                .child(pill("undo-note", "Undo last", t).on_press(|s: &mut State| {
                    s.editor.pane.notes.pop();
                })),
        );
    }
    if let Some(tab) = p.current() {
        let height = if p.height > 0. {
            p.height
        } else {
            (cx.window_size().1 - 243.).max(40.)
        };
        let viewport = col()
            .key("editor-viewport")
            .w_full()
            .grow(1.)
            .shrink()
            .min_h(0.)
            .clip_rounded(0.)
            .on_layout(|s: &mut State, [_, _, _, height]| s.editor.pane.height = height)
            .child(views(tab, height, t, p.width).pin(Some(0.), Some(0.), Some(0.), Some(0.)));
        content = content
            .child(strip(p, t))
            .child(actions(p, tab, t, s.editor.query_available(), crate::pages::review_available(s)));
        if let Some(message)=tab.disk.warning() {
            content=content.child(label(message,12.,500.,t.waiting)
                .key("editor-disk-warning").w_full().px(10.).py(5.).wrap());
        }
        content=content.child(viewport);
        if p.database.visible {
            content = content.child(database::panel(p, t));
        }
        content = content.child(status(p, tab, t));
    } else {
        content = content.child(empty(t));
    }
    root = root.child(body.child(content));
    if let Some(prompt) = recovery::dialog(p, t) {
        return root.child(prompt);
    }
    if let Some(prompt) = language::dialog(p, t) {
        return root.child(prompt);
    }
    if let Some(index) = p.discard {
        root = root.child(confirm_close(p, index, t));
    }
    if let Some(guide) = vim::guide(p, t) {
        root = root.child(guide);
    }
    if let Some(query) = &p.picker {
        root = root.child(picker::dialog(query, p.width, t));
    }
    root
}
