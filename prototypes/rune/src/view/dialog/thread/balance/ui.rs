use super::*;

pub(in crate::view::dialog::thread) fn selector(s: &State) -> Option<El> {
    let d = &s.ui.dialog;
    if !enabled(d) || s.sample {
        return None;
    }
    let host = if d.host.is_empty() {
        "This machine"
    } else {
        &d.host
    };
    let label = if active(d) {
        d.choice.balance.mode.label()
    } else {
        host
    };
    Some(picker(s, "placement", "globe", label).label(format!("Placement · {label}")))
}

pub(in crate::view::dialog::thread) fn menu(s: &State, mut list: El) -> El {
    let t = &s.theme;
    let d = &s.ui.dialog;
    let here = if d.host.is_empty() {
        "This machine"
    } else {
        &d.host
    };
    for (mode, key, caption, detail) in [
        (
            Placement::Manual,
            "manual",
            here,
            "Start here without balancing",
        ),
        (
            Placement::Online,
            "online",
            "Automatic",
            "Balance across compatible online machines",
        ),
        (
            Placement::Always,
            "always",
            "Always on only",
            "Use only machines marked as always on",
        ),
    ] {
        let selected = mode == d.choice.balance.mode;
        list = list.child(
            row()
                .w_full()
                .h(36.)
                .px(10.)
                .center_y()
                .gap(8.)
                .radius(6.)
                .key(format!("choose-placement-{key}"))
                .label(caption.to_owned())
                .role("option")
                .focusable(true)
                .fill(c(if selected { t.selected } else { t.panel }))
                .hover(c(t.hover))
                .child(label(caption, 13., 550., t.text).w(125.).truncate())
                .child(
                    label(detail, 12., 430., t.muted)
                        .min_w(0.)
                        .grow(1.)
                        .truncate(),
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    let d = &mut s.ui.dialog;
                    if !enabled(d) || d.busy {
                        return;
                    }
                    d.choice.balance.mode = mode;
                    d.choice.picker = None;
                    d.error = None;
                    tx.focus_when_shown("dialog-input", false);
                }),
        );
    }
    list
}

pub(in crate::view::dialog::thread) fn hint(s: &State) -> Option<El> {
    let d = &s.ui.dialog;
    if !active(d) {
        return None;
    }
    let options = candidates(s);
    let branch = base(d);
    let t = &s.theme;
    let text = if branch.is_empty() {
        "Select a base branch before finding a machine.".into()
    } else if options.is_empty() {
        "No eligible machine online. Check Machines or choose Manual.".into()
    } else {
        let names = options
            .iter()
            .map(|r| r.machine.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        format!("Review a destination before sending  ·  {names}  ·  Uses its copy of {branch}")
    };
    Some(
        label(
            text,
            12.,
            450.,
            if options.is_empty() || branch.is_empty() {
                t.waiting
            } else {
                t.muted
            },
        )
        .key("placement-hint")
        .wrap(),
    )
}

pub(in crate::view::dialog) fn popup(s: &State, w: f32, h: f32) -> Option<El> {
    let d = &s.ui.dialog;
    let b = &d.choice.balance;
    let t = &s.theme;
    if b.review.is_none() && b.pending.is_none() {
        return None;
    }
    let mut panel = col()
        .key("placement-review")
        .role("dialog")
        .label("Review automatic placement")
        .modal_tx(true, cancel)
        .on_key_preview(|s: &mut State, ev, tx| {
            if ev.key == Key::Escape {
                cancel(s, tx);
                true
            } else {
                ev.mods.cmd && ev.key == Key::Enter
            }
        })
        .w((w - 32.).min(515.))
        .max_h(h * 0.85)
        .scroll(ScrollSpec::default())
        .gap(12.)
        .padding(20.)
        .radius(14.)
        .fill(c(t.elevated))
        .border(1., c(t.border));
    let mut footer = row()
        .w_full()
        .center_y()
        .gap(10.)
        .child(compare::control(t, "placement-back", "Back to draft", false).on_press(cancel))
        .child(spring());
    if let Some(batch) = &b.pending {
        panel = panel
            .child(
                label(batch.status(), 15., 550., t.text)
                    .key("placement-probe")
                    .wrap(),
            )
            .child(
                label(
                    "No prompt or attachments have been sent.",
                    13.,
                    450.,
                    t.muted,
                )
                .wrap(),
            );
    } else if let Some((ctx, approved)) = &b.review {
        let route = &approved.route;
        let load = &approved.load;
        let operation = if ctx.method == "compose.plan" {
            "plan"
        } else {
            "chat"
        };
        let cpu = load
            .cpu
            .map_or("CPU unavailable".into(), |v| format!("CPU {v:.0}%"));
        let mem = load.free_mib.map_or("RAM unavailable".into(), |x| {
            format!("{:.1} GiB free", x as f64 / 1024.)
        });
        let model = ctx.initial["model"]
            .as_str()
            .filter(|v| !v.is_empty())
            .unwrap_or("Default");
        let effort = ctx.initial["effort"]
            .as_str()
            .map_or(String::new(), |l| format!(" · {l}"));
        let access = if ctx.method == "compose.plan" {
            "read-only plan"
        } else {
            ctx.initial["access"].as_str().unwrap_or("ask")
        };
        let machine = if route.host.is_empty() {
            format!("{} (this machine)", route.machine)
        } else if route.machine != route.host {
            format!("{} ({})", route.machine, route.host)
        } else {
            route.machine.clone()
        };
        panel=panel.child(label(format!("Start {operation} on {machine}?"),18.,600.,t.text).key("placement-destination").wrap())
            .child(label(format!("{} of {} chats running  ·  {cpu}  ·  {mem}",load.active,route.policy.limit),13.,450.,t.muted).wrap())
            .child(col().w_full().gap(5.).padding(12.).radius(8.).fill(c(t.panel))
                .child(label(format!("{}  ·  {}  ·  {}",route.name,route.repo,ctx.base),14.,550.,t.text).key("placement-repo").wrap())
                .child(label(&route.path,12.,450.,t.muted).wrap())
                .child(label(format!("{}  ·  {model}{effort}  ·  {access}",ctx.agent.name),13.,500.,t.text).wrap()))
            .child(label("This uses the destination’s copy of the branch. Saturn will send your prompt and the files listed below. Charges may apply.",13.,450.,t.text).wrap());
        if ctx.request["prompt"] != ctx.initial["prompt"] {
            panel = panel.child(
                label(
                    "Includes the reviewed linked conversation context.",
                    13.,
                    500.,
                    t.waiting,
                )
                .key("placement-linked")
                .wrap(),
            );
        }
        for (i, item) in ctx.items.iter().enumerate() {
            panel = panel.child(
                label(item.name(), 13., 500., t.accent)
                    .key(format!("placement-file-{i}"))
                    .wrap(),
            );
        }
        panel = panel.child(
            label(
                format!(
                    "After launch, remember “{}” for this project in this window.",
                    ctx.mode.label()
                ),
                12.,
                450.,
                t.muted,
            )
            .wrap(),
        );
        let action = if b.uncertain {
            panel=panel.child(label("A previous launch was unconfirmed. Verify the thread list to avoid starting a second paid chat.",13.,500.,t.waiting).wrap());
            "I checked · Retry"
        } else {
            "Confirm and start"
        };
        footer =
            footer.child(compare::control(t, "placement-confirm", action, true).on_press(confirm));
    }
    Some(shade(h).child(panel.child(footer)))
}
