//! Controls around Rune's shaped, highlighted code and themed diagram scenes.
use super::*;

pub(super) fn frames(doc: Markdown, d: &Rc<Document>) -> Markdown {
    let code = d.clone();
    let diff = d.clone();
    let drawings = d.clone();
    let view = d.view.clone();
    doc.code_wrap(move |i, _| view.wrapped.contains(&i))
        .code_frame(move |card, f| {
            let lang = f.language.unwrap_or("");
            let id = format!("{}-code-{}", code.id, f.index);
            let meta = code
                .fences
                .get(f.index)
                .filter(|m| m.matches(lang, f.source))
                .or_else(|| code.fences.iter().find(|m| m.matches(lang, f.source)));
            let complete = !f.open && meta.is_some_and(source::Fence::complete);
            let t = &code.theme;
            let mut head = header(
                if lang.is_empty() { "Code" } else { lang },
                meta.and_then(source::Fence::title),
                t,
            );
            if complete
                && lang.eq_ignore_ascii_case("html")
                && let Some(preview) = crate::browser::HTML_PREVIEW
            {
                let body = f.source.to_owned();
                head = head.child(
                    control(format!("{id}-preview"), "Preview", t)
                        .label("Preview HTML")
                        .on_press(move |s: &mut State, tx: &mut Tx| preview(s, &body, tx)),
                );
            }
            if complete
                && runnable(lang, f.source)
                && let Some(run) = code.run.clone()
            {
                let body = f.source.to_owned();
                head = head.child(
                    control(format!("{id}-run"), "Run in terminal", t)
                        .on_press(move |s: &mut State, tx: &mut Tx| run(s, &body, tx)),
                );
            }
            let scope = code.scope.clone();
            let index = f.index;
            head = head
                .child(
                    control(
                        format!("{id}-wrap"),
                        if f.wrapped { "Unwrap" } else { "Wrap" },
                        t,
                    )
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        toggle(&mut host::interaction_mut(s).change(&scope).wrapped, index);
                        tx.instant();
                    }),
                )
                .child(code.copy(&id, "Copy code", f.source));
            block(&id, t).child(head).child(card)
        })
        .diff_frame(move |card, f| {
            let id = format!("{}-diff-{}", diff.id, f.index);
            let head =
                header("diff", None, &diff.theme).child(diff.copy(&id, "Copy code", f.source));
            block(&id, &diff.theme).child(head).child(card)
        })
        .diagram_renderer(move |src, f| {
            let t = &drawings.theme;
            let id = format!("{}-diagram-{}", drawings.id, f.index);
            let mut head = header("Mermaid", None, t);
            let mut frame = block(&id, t);
            let scope = drawings.scope.clone();
            let index = f.index;
            let text = drawings.view.source.contains(&index);
            let source = || {
                row().w_full().scroll_x().padding(12.).child(
                    mono(src, t.code_font, t.text)
                        .selectable(true)
                        .key(format!("{id}-source-text")),
                )
            };
            let drawn = if src.len() > 100_000 {
                Err("Diagram exceeds the preview limit".to_owned())
            } else if text {
                Ok(source())
            } else {
                draw(src, f.style)
            };
            let title = if text {
                "Diagram"
            } else if drawn.is_err() {
                "Retry"
            } else {
                "Source"
            };
            let failed = drawn.is_err();
            head = head.child(control(format!("{id}-toggle"), title, t).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    let view = host::interaction_mut(s).change(&scope);
                    if !failed {
                        toggle(&mut view.source, index);
                    }
                    tx.instant();
                },
            ));
            if !text && drawn.is_ok() {
                let source = Rc::from(src);
                head = head.child(control(format!("{id}-expand"), "Expand", t).on_press(
                    move |s: &mut State, tx: &mut Tx| {
                        popup::open(
                            s,
                            Panel::Diagram {
                                source: Rc::clone(&source),
                                zoom: 1.,
                            },
                            tx,
                        )
                    },
                ));
            }
            frame = frame.child(head.child(drawings.copy(&id, "Copy diagram source", src)));
            let body = match drawn {
                Ok(canvas) => row().w_full().scroll_x().child(canvas),
                Err(message) => {
                    frame = frame.child(
                        label(message, t.small_font, 480., t.waiting)
                            .wrap()
                            .px(12.)
                            .pt(8.),
                    );
                    source()
                }
            };
            Some(frame.child(body))
        })
}

fn block(id: &str, t: &Appearance) -> El {
    col()
        .key(id.to_owned())
        .w_full()
        .min_w(0.)
        .fill(c(t.code))
        .radius(8.)
        .border(1., c(t.divider))
}

fn header(lang: &str, title: Option<&str>, t: &Appearance) -> El {
    let mut row = row()
        .w_full()
        .h(34.)
        .center_y()
        .pl(12.)
        .pr(4.)
        .gap(4.)
        .border_sides([0., 0., 1., 0.], c(t.divider))
        .child(label(lang, 12., 550., t.muted).max_w(92.).truncate());
    if let Some(title) = title {
        row = row.child(label(title, 12., 500., t.text).pl(5.).shrink().truncate());
    }
    row.child(el().grow(1.))
}

fn draw(source: &str, style: &MarkdownStyle) -> Result<El, String> {
    rune_kit_core::mermaid::try_render(source, style)
        .map_err(|error| format!("Cannot draw this diagram · {error}"))
}

/// Do not let a visually single-line action inject terminal control bytes
/// or disguise its content with Unicode directional and formatting controls.
pub(in crate::chat) fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c,
        '\u{ad}'|'\u{600}'..='\u{605}'|'\u{61c}'|'\u{6dd}'|'\u{70f}'|'\u{890}'..='\u{891}'|
        '\u{8e2}'|'\u{180e}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|
        '\u{2060}'..='\u{206f}'|'\u{feff}'|'\u{fff9}'..='\u{fffb}'|
        '\u{110bd}'|'\u{110cd}'|'\u{13430}'..='\u{1343f}'|'\u{1bca0}'..='\u{1bca3}'|
        '\u{1d173}'..='\u{1d17a}'|'\u{e0001}'|'\u{e0020}'..='\u{e007f}')
}

pub(super) fn runnable(lang: &str, command: &str) -> bool {
    ["sh", "bash", "zsh", "fish", "shell"]
        .iter()
        .any(|l| lang.eq_ignore_ascii_case(l))
        && !command.trim().is_empty()
        && command.len() <= 16 * 1024
        && !command.trim_end().ends_with('\\')
        && !command.chars().any(unsafe_char)
}
