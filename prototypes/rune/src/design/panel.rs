use super::*;
use crate::{
    settings,
    style::{c, icon, label, spring},
    view,
};
use rune_ui::{Cursor, Drag, Phase, col, el, row};
use serde_json::json;

pub(crate) fn visible(s: &State) -> bool {
    s.design.panel
        && s.page == "design"
        && s.active.is_some()
        && crate::settings::packages::native(s, "design")
}

pub(crate) fn width(s: &State, space: f32) -> f32 {
    if visible(s) {
        s.design
            .panel_width
            .clamp(360., (space - 360.).max(360.))
            .min(space.max(0.))
    } else {
        0.
    }
}

fn header(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("artifact-heading")
        .w_full()
        .h(43.)
        .px(10.)
        .center_y()
        .gap(8.)
        .border_sides([0., 0., 1., 0.], c(t.divider))
        .child(icon("canvas", 17., t.accent))
        .child(label("Artifact mode", 15., 600., t.text))
        .child(spring())
        .child(
            row()
                .key("artifact-close")
                .role("button")
                .label("Close Artifact mode")
                .focusable(true)
                .h(28.)
                .px(10.)
                .radius(7.)
                .hover(c(t.hover))
                .child(icon("x", 14., t.muted))
                .child(label("Close", 12., 500., t.text))
                .on_press(|s: &mut State, tx: &mut Tx| super::close_panel(s, tx)),
        )
}

pub(crate) fn dock(
    s: &State,
    cx: &mut Cx<State>,
    space: f32,
    group: El,
    overlay: bool,
) -> El {
    if !visible(s) {
        return group;
    }
    let width = if overlay {
        s.design
            .panel_width
            .clamp(360., space.max(360.))
            .min(space.max(0.))
    } else {
        width(s, space)
    };
    let grip = el()
        .key("artifact-grip")
        .absolute(0., 0.)
        .h_full()
        .w(5.)
        .cursor(Cursor::ResizeColumn)
        .hover(c(s.theme.accent).alpha(0.4))
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            if d.phase == Phase::Down {
                d.data = width;
            }
            let max = if overlay { space } else { (space - 360.).max(360.) };
            s.design.panel_width = if d.clicks == 2 {
                720.
            } else {
                (d.data - d.dx).clamp(360., max.max(360.))
            };
            if d.phase == Phase::Up && !d.cancelled() {
                settings::patch(
                    s,
                    "design_width",
                    json!(s.design.panel_width.round() as u64),
                    tx,
                );
            }
            tx.instant();
        });
    let content = col()
        .key("artifact-slot")
        .label("Artifact mode")
        .w(width)
        .h_full()
        .min_h(0.)
        .clip_x()
        .border_sides([0., 0., 0., 1.], c(s.theme.divider))
        .fill(c(s.theme.side))
        .child(header(s))
        .child(
            col()
                .w_full()
                .h(0.)
                .min_h(0.)
                .grow(1.)
                .child(view::components::decorate(s, "design", super::render(s, cx))),
        )
        .child(grip);
    group.child(if overlay {
        content.pin(None, Some(0.), Some(0.), None)
    } else {
        content
    })
}
