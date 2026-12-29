//! A preview never writes a package or changes the slot's current provider.
use super::*;
use crate::{extensions::compile_bar, view::scripted};

pub(super) struct Preview {
    code: String,
    result: Result<Node, String>,
}

impl Preview {
    pub(super) fn compile(code: &str) -> Self {
        Self {
            code: code.to_owned(),
            result: compile_bar(code).map_err(|e| format!("{e:#}")),
        }
    }
}

pub(super) fn render(s: &State, editor: &Editor, width: f32) -> (El, f32) {
    let t = &s.theme;
    let mut panel = col().w_full().gap(8.);
    let mut head = row()
        .w_full()
        .center_y()
        .gap(8.)
        .h(30.)
        .child(icon("canvas", 15., t.accent))
        .child(label(
            format!("{} preview", editor.slot.label()),
            13.,
            600.,
            t.text,
        ))
        .child(spring());
    let last = editor.preview.as_ref();
    let stale = last.is_some_and(|p| p.code != editor.text.text);
    if last.is_none() || stale {
        head = head.child(
            controls::pill(
                t,
                "extension-preview",
                if last.is_some() {
                    "Update preview"
                } else {
                    "Run preview"
                },
                false,
            )
            .radius(8.)
            .on_press(|s: &mut State| {
                if let Some(editor) = &mut s.settings.plugins.source {
                    editor.preview = Some(Preview::compile(&editor.text.text));
                }
            }),
        );
    } else {
        head = head.child(label("Read only", 12., 400., t.dim));
    }
    panel = panel.child(head);
    let Some(last) = last else {
        return (
            panel.child(label(
                "Check the source first. A preview runs the script once and leaves your active plugins unchanged.",
                12., 400., t.muted,
            ).wrap()),
            68.,
        );
    };
    if stale {
        panel = panel.child(
            label("Draft changed since the last preview", 12., 400., t.waiting)
                .key("extension-stale"),
        );
    }
    let content = match &last.result {
        Ok(node) => scripted::bar(s, node, width, None).unwrap_or_else(|| {
            row().w_full().h(36.).px(12.).center_y().child(label(
                "No visible items at this width",
                12.,
                400.,
                t.muted,
            ))
        }),
        Err(message) => label(message, 12., 400., t.error)
            .key("extension-preview-error")
            .padding(10.)
            .wrap_anywhere(),
    };
    (
        panel.child(
            col()
                .w_full()
                .key("extension-preview-output")
                .label("Read-only script preview")
                .fill(c(t.panel))
                .border(1., c(t.border))
                .radius(8.)
                .clip_rounded(8.)
                .child(content),
        ),
        if stale { 112. } else { 88. },
    )
}
