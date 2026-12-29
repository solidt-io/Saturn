//! Window-local menus. Actions are removed before callbacks so that a second
//! click cannot replay a confirmation or apply an old clipboard request.
use super::*;

pub(in crate::chat) type Action = Rc<dyn Fn(&mut State, &mut Tx)>;

pub(in crate::chat) fn action(f: impl Fn(&mut State, &mut Tx) + 'static) -> Action {
    Rc::new(f)
}

pub(super) enum Panel {
    Menu {
        title: &'static str,
        at: Option<PointerPress>,
        items: Vec<(&'static str, Action)>,
    },
    Diagram {
        source: Rc<str>,
        zoom: f32,
    },
    Confirm {
        cwd: String,
        command: String,
        run: Action,
    },
}

fn close(s: &mut State, tx: &mut Tx) {
    host::interaction_mut(s).panel = None;
    tx.instant();
}

pub(super) fn open(s: &mut State, panel: Panel, tx: &mut Tx) {
    let target = match &panel {
        Panel::Menu { .. } => "markdown-menu-0",
        Panel::Diagram { .. } => "markdown-diagram-close",
        Panel::Confirm { .. } => "markdown-run-cancel",
    };
    host::interaction_mut(s).panel = Some(panel);
    tx.focus_when_shown(target, true);
    tx.instant();
}

fn picked(s: &mut State, index: usize, tx: &mut Tx) {
    if let Some(Panel::Menu { items, .. }) = host::interaction_mut(s).panel.take()
        && let Some((_, f)) = items.get(index)
    {
        f(s, tx);
    }
    tx.instant();
}

fn accept(s: &mut State, tx: &mut Tx) {
    if let Some(Panel::Confirm { run, .. }) = host::interaction_mut(s).panel.take() {
        run(s, tx);
    }
    tx.instant();
}

fn zoom(s: &mut State, factor: f32, tx: &mut Tx) {
    if let Some(Panel::Diagram { zoom, .. }) = &mut host::interaction_mut(s).panel {
        *zoom = if factor == 0. {
            1.
        } else {
            (*zoom * factor).clamp(0.25, 4.)
        };
        tx.instant();
    }
}

fn diagram(t: &Appearance, src: &str, factor: f32, width: f32, height: f32) -> El {
    let head = row()
        .w_full()
        .h(36.)
        .center_y()
        .gap(6.)
        .child(label("Mermaid", 14., 560., t.text))
        .child(el().grow(1.))
        .child(
            tool("markdown-diagram-out", "minus", "Zoom out", 14., t)
                .on_press(|s: &mut State, tx: &mut Tx| zoom(s, 0.8, tx)),
        )
        .child(
            control(
                "markdown-diagram-reset",
                &format!("{:.0}%", factor * 100.),
                t,
            )
            .on_press(|s: &mut State, tx: &mut Tx| zoom(s, 0., tx)),
        )
        .child(
            tool("markdown-diagram-in", "plus", "Zoom in", 14., t)
                .on_press(|s: &mut State, tx: &mut Tx| zoom(s, 1.25, tx)),
        )
        .child(tool("markdown-diagram-close", "x", "Close diagram", 14., t).on_press(close));
    let frame = col()
        .key("markdown-expanded")
        .role("dialog")
        .label("Mermaid diagram")
        .modal_tx(true, close)
        .w(width)
        .h(height)
        .padding(14.)
        .gap(12.)
        .radius(12.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .child(head);
    let Some(d) = rune_kit_core::mermaid::drawing(src, &style(t), width - 48.) else {
        return frame.child(mono(src, t.code_font, t.text).wrap().selectable(true));
    };
    let [w, h] = d.size;
    let size = (w * factor, h * factor);
    let canvas = el().size(size.0, size.1).center().child(d.el.scale(factor));
    frame.child(
        col()
            .w_full()
            .min_h(0.)
            .grow(1.)
            .scroll(ScrollSpec::default())
            .child(
                row().w_full().scroll_x().child(
                    col()
                        .min_w(width - 28.)
                        .min_h(height - 76.)
                        .center()
                        .child(canvas),
                ),
            ),
    )
}

pub(crate) fn modal(s: &State, cx: &Cx<State>) -> Option<El> {
    let panel = host::interaction(s).panel.as_ref()?;
    let t = &s.theme;
    let w = cx.window_width();
    let h = cx.window_height();
    let scrim = col().pin(Some(0.), Some(0.), Some(0.), Some(0.)).center();
    let body = match panel {
        Panel::Menu { title, at, items } => {
            let width = 204f32.min((w - 18.).max(122.));
            let height = items.len() as f32 * 32. + 42.;
            let mut list = col()
                .key("markdown-menu")
                .role("menu")
                .label(*title)
                .w(width)
                .max_h((h - 18.).max(100.))
                .padding(6.)
                .gap(2.)
                .fill(c(t.elevated))
                .border(1., c(t.border))
                .radius(9.)
                .modal_tx(true, close)
                .child(label(*title, 12., 540., t.muted).h(26.).px(10.).pt(5.));
            if let Some(p) = at {
                let x = (p.x - 6.).clamp(8., (w - width - 8.).max(8.));
                let y = (if p.y + height > h { p.y - height } else { p.y })
                    .clamp(8., (h - height - 8.).max(8.));
                list = list.absolute(x, y);
            }
            let n = items.len();
            for (i, (name, _)) in items.iter().enumerate() {
                list = list.child(
                    row()
                        .key(format!("markdown-menu-{i}"))
                        .role("menuitem")
                        .label(*name)
                        .focusable(true)
                        .w_full()
                        .h(30.)
                        .center_y()
                        .px(10.)
                        .radius(5.)
                        .hover(c(t.hover))
                        .child(label(*name, 13., 460., t.text))
                        .on_key(move |_: &mut State, k, tx| {
                            let target = match k.key {
                                rune_ui::Key::Down => (i + 1) % n,
                                rune_ui::Key::Up => (i + n - 1) % n,
                                _ => return false,
                            };
                            tx.focus(format!("markdown-menu-{target}"), true);
                            true
                        })
                        .on_press(move |s: &mut State, tx: &mut Tx| picked(s, i, tx)),
                );
            }
            return Some(scrim.child(list));
        }
        Panel::Diagram { source, zoom } => {
            diagram(t, source, *zoom, (w - 54.).max(280.), (h - 54.).max(160.))
        }
        Panel::Confirm { cwd, command, .. } => col()
            .key("markdown-run-dialog")
            .role("alertdialog")
            .label("Run in a new terminal?")
            .modal_tx(true, close)
            .w(560.)
            .max_w_frac(0.94)
            .max_h((h - 44.).max(184.))
            .scroll(ScrollSpec::default())
            .padding(18.)
            .gap(12.)
            .radius(12.)
            .fill(c(t.elevated))
            .border(1., c(t.border))
            .child(label("Run in a new terminal?", 17., 600., t.text))
            .child(label(cwd, 13., 440., t.muted).wrap_anywhere())
            .child(
                mono(command, t.code_font, t.text)
                    .wrap_anywhere()
                    .selectable(true)
                    .padding(12.)
                    .radius(8.)
                    .fill(c(t.code)),
            )
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.)
                    .child(control("markdown-run-cancel", "Cancel", t).on_press(close))
                    .child(el().grow(1.))
                    .child(
                        control("markdown-run-confirm", "Run in terminal", t)
                            .fill(c(t.error_panel))
                            .on_press(accept),
                    ),
            ),
    };
    Some(scrim.fill(c(0x000000).alpha(0.56)).child(body))
}
