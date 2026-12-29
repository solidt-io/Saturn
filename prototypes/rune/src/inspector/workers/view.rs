use super::*;

pub(super) fn button(key: impl Into<String>, title: &str, t: &Appearance, on: bool) -> El {
    let (fill, color) = if on {
        (t.working, t.side)
    } else {
        (t.button, t.text)
    };
    row()
        .key(key.into())
        .label(title.to_owned())
        .role("button")
        .focusable(true)
        .h(28.)
        .px(11.)
        .radius(14.)
        .gap(6.)
        .center()
        .fill(c(fill))
        .border(1., c(if on { fill } else { t.border }))
        .hover(c(if on { t.accent } else { t.hover }))
        .child(label(title, 12., 550., color).truncate())
}

pub(super) fn small(text: impl Into<String>, t: &Appearance) -> El {
    label(text, 12., 400., t.muted).wrap()
}
pub(super) fn panel(t: &Appearance) -> El {
    col()
        .w_full()
        .min_w(0.)
        .gap(10.)
        .padding(14.)
        .radius(10.)
        .fill(c(t.background))
        .border(1., c(t.border))
}
pub(super) fn check(key: impl Into<String>, title: &str, t: &Appearance, checked: bool) -> El {
    let mut box_ = row()
        .size(16., 16.)
        .radius(5.)
        .border(1., c(if checked { t.working } else { t.border }))
        .center();
    if checked {
        box_ = box_.fill(c(t.working)).child(icon("check", 12., t.side));
    }
    row()
        .key(key.into())
        .role("checkbox")
        .label(title.to_owned())
        .items_center()
        .gap(8.)
        .focusable(true)
        .py(4.)
        .radius(6.)
        .hover(c(t.hover))
        .child(box_)
        .child(label(title, 12.5, 500., t.text).shrink().wrap())
}

pub(super) fn selector(key: &str, title: &str, t: &Appearance, active: bool) -> El {
    row()
        .key(key.to_owned())
        .role("button")
        .label(title.to_owned())
        .focusable(true)
        .h(30.)
        .items_center()
        .radius(8.)
        .px(8.)
        .gap(4.)
        .border(1., c(t.border))
        .fill(c(if active { t.selected } else { t.panel }))
        .hover(c(t.hover))
        .child(
            label(title, 12.5, 450., t.text)
                .w(0.)
                .min_w(0.)
                .grow(1.)
                .truncate(),
        )
        .child(icon("chev-d", 12., t.muted))
}

pub(super) fn render(s: &State, width: f32, height: f32) -> El {
    let t = &s.theme;
    let ui = &s.inspector.workers;
    let compact = width < 730.;
    let heading = row()
        .items_center()
        .gap(8.)
        .child(icon("laptop", 16., t.muted))
        .child(label("Personal workers", 16., 650., t.text))
        .child(
            label(
                s.active().map_or("", |r| r.title.as_str()),
                13.,
                400.,
                t.muted,
            )
            .w(0.)
            .grow(1.)
            .truncate(),
        )
        .child(button("workers-close", "Close", t, false).on_press(close));
    let n = ui.queue.as_ref().map_or(0, Vec::len);
    let mut tabs = row().items_center().gap(8.);
    for (queue, key, text) in [
        (false, "access", "Access".to_owned()),
        (true, "queue", format!("Queue ({n})")),
    ] {
        tabs = tabs.child(
            button(
                format!("workers-tab-{key}"),
                &text,
                t,
                queue == ui.tab_queue,
            )
            .on_press(move |s: &mut State, tx: &mut Tx| {
                let ui = &mut s.inspector.workers;
                if ui.writing {
                    return;
                }
                ui.tab_queue = queue;
                ui.picker = None;
                ui.report = None;
                refresh(s, tx);
            }),
        );
    }
    tabs = tabs.child(spring());
    if ui.writing {
        tabs = tabs.child(small("Saving…", t));
    } else {
        tabs = tabs.child(button("workers-refresh", "Refresh", t, false).on_press(
            |s: &mut State, tx: &mut Tx| {
                let ui = &mut s.inspector.workers;
                ui.agents.clear();
                ui.errors.clear();
                refresh(s, tx);
            },
        ));
        if !ui.tab_queue && ui.changed() {
            tabs = tabs.child(button("workers-revert", "Reset", t, false).on_press(
                |s: &mut State| {
                    let ui = &mut s.inspector.workers;
                    if ui.writing {
                        return;
                    }
                    ui.draft = ui.saved.clone().unwrap_or_default();
                    ui.conflict = false;
                    ui.picker = None;
                },
            ));
            if !ui.conflict && !ui.errors.contains_key("workers.list") {
                tabs = tabs.child(button("workers-save", "Save access", t, true).on_press(
                    |s: &mut State, tx: &mut Tx| {
                        let ui = &s.inspector.workers;
                        if ui.saved.is_none()
                            || ui.conflict
                            || !ui.changed()
                            || ui.errors.contains_key("workers.list")
                        {
                            return;
                        }
                        let params = json!({"targets":ui.draft});
                        write(s, "workers.configure", params, tx);
                    },
                ));
            }
        }
    }
    let mut dialog = col()
        .key("workers-dialog")
        .role("dialog")
        .label("Personal workers")
        .modal_tx(true, close)
        .focusable(true)
        .w(920.)
        .max_w((width - 28.).max(200.))
        .h((height * 0.86).min(860.))
        .max_h((height - 28.).max(120.))
        .padding(if compact { 12. } else { 18. })
        .gap(12.)
        .radius(14.)
        .fill(c(t.panel))
        .border(1., c(t.border))
        .child(heading);
    let native=crate::view::components::wraps(s,"view.workers");
    if native {
    dialog = dialog.child(tabs);
    if ui.conflict {
        dialog=dialog.child(label("Worker access changed in another window. Reset this draft and review the current grants.",12.5,500.,t.waiting).wrap());
    }
    if !ui.errors.is_empty() {
        let mut errors = col()
            .key("workers-errors")
            .max_h(88.)
            .gap(4.)
            .scroll(ScrollSpec {
                stick_bottom: false,
            });
        for (key, error) in &ui.errors {
            errors = errors.child(label(format!("{key} · {error}"), 12., 450., t.error).wrap());
        }
        dialog = dialog.child(errors);
    }
    let content = if ui.tab_queue {
        queue::render(s, compact)
    } else {
        access::render(s, compact)
    };
    dialog = dialog.child(
        col()
            .key(if ui.tab_queue {
                "worker-queue"
            } else {
                "worker-access"
            })
            .w_full()
            .min_h(0.)
            .grow(1.)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(crate::view::components::decorate(s,"view.workers",content)),
    );
    } else {
        dialog=dialog.child(crate::view::components::decorate(s,"view.workers",el()));
    }
    col()
        .key("workers-overlay")
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .center()
        .fill(Color::BLACK.alpha(0.55))
        .child(dialog)
}
