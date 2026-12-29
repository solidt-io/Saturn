//! Small workspace previews for themes and layout presets. These are native
//! controls, so they follow the same palette and scale as the workspace.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Rail {
    Left,
    Right,
    Hidden,
}

fn line(width: f32, color: u32, alpha: f32) -> El {
    el().w_frac(width)
        .h(3.)
        .radius(2.)
        .fill(c(color).alpha(alpha))
}

fn workspace(t: &Appearance, rail: Rail) -> El {
    let side = col()
        .h_full()
        .w_frac(0.23)
        .padding(6.)
        .gap(6.)
        .fill(c(t.rail_start))
        .child(line(0.63, t.accent, 0.9))
        .child(el().w_full().h(9.).radius(2.).fill(c(t.selected)))
        .child(line(0.92, t.muted, 0.4))
        .child(line(0.67, t.muted, 0.4))
        .child(line(0.81, t.muted, 0.4))
        .child(spring())
        .child(line(0.5, t.idle, 0.8));
    let chat = col()
        .w(0.)
        .grow(1.)
        .h_full()
        .padding(7.)
        .gap(5.)
        .child(
            row()
                .w_full()
                .child(spring())
                .child(el().w_frac(0.7).h(9.).radius(3.).fill(c(t.ink))),
        )
        .child(line(0.91, t.text, 0.7))
        .child(line(0.7, t.muted, 0.5))
        .child(spring())
        .child(
            el().w_full()
                .h(12.)
                .radius(4.)
                .fill(c(t.panel))
                .border(1., c(t.border)),
        );
    let code = col()
        .w_frac(0.46)
        .h_full()
        .padding(7.)
        .gap(5.)
        .fill(c(t.code))
        .child(line(0.68, t.accent, 0.94))
        .child(line(0.82, t.text, 0.75))
        .child(line(0.5, t.idle, 0.83))
        .child(line(0.88, t.waiting, 0.84))
        .child(line(0.62, t.muted, 0.55));
    let panes = col()
        .w(0.)
        .grow(1.)
        .h_full()
        .fill(c(t.background))
        .child(
            row()
                .w_full()
                .h(13.)
                .px(6.)
                .center_y()
                .gap(4.)
                .fill(c(t.surface_start))
                .child(el().size(5., 5.).radius(2.).fill(c(t.ink)))
                .child(line(0.27, t.text, 0.5))
                .child(spring())
                .child(line(0.12, t.muted, 0.5)),
        )
        .child(row().w_full().h(0.).grow(1.).child(chat).child(code));
    let window = row()
        .w_full()
        .h(78.)
        .clip_rounded(6.)
        .radius(6.)
        .border(1., c(t.border));
    match rail {
        Rail::Left => window.child(side).child(panes),
        Rail::Right => window.child(panes).child(side),
        Rail::Hidden => window.child(panes),
    }
}

pub(super) fn card(t: &Appearance, key: &str, name: &str, on: bool) -> El {
    col()
        .key(key.to_owned())
        .label(name.to_owned())
        .role("button")
        .focusable(true)
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .padding(9.)
        .radius(12.)
        .gap(9.)
        .border(1., c(if on { t.ink } else { t.border }))
        .fill(c(if on { t.selected } else { t.elevated }).alpha(if on { 0.72 } else { 0.92 }))
        .hover(c(if on { t.selected } else { t.hover }))
}

pub(super) fn preview(t: &Appearance, palette: Option<&Appearance>, rail: Rail) -> El {
    if let Some(colors) = palette {
        workspace(colors, rail)
    } else {
        row()
            .w_full()
            .h(78.)
            .radius(6.)
            .center()
            .fill(c(t.panel))
            .child(icon("canvas", 24., t.accent))
    }
}

pub(super) fn caption(t: &Appearance, name: &str, on: bool) -> El {
    let mut check = el().size(16., 16.).radius(8.).center();
    if on {
        check = check
            .fill(c(t.accent))
            .child(icon("check", 12., t.background));
    } else {
        check = check.border(1., c(t.dim).alpha(0.55));
    }
    row()
        .w_full()
        .center_y()
        .px(3.)
        .gap(6.)
        .child(label(name, 13., 600., t.text).grow(1.).min_w(0.).truncate())
        .child(check)
}

pub(super) fn grid(cards: Vec<El>, columns: usize) -> El {
    let mut grid = col().w_full().gap(10.);
    let mut line = row().w_full().gap(10.);
    let mut used = 0;
    for card in cards {
        line = line.child(card);
        used += 1;
        if used == columns {
            grid = grid.child(line);
            used = 0;
            line = row().w_full().gap(10.);
        }
    }
    if used > 0 {
        for _ in used..columns {
            line = line.child(spring().w(0.));
        }
        grid = grid.child(line);
    }
    grid
}
