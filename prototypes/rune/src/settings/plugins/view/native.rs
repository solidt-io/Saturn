use super::*;
use crate::extensions::{Package, Slot};

fn permission(s: &State, plugin: &Package) -> El {
    let host = &s.extensions;
    let t = &s.theme;
    let mut prompt = col()
        .key("extension-permission")
        .w_full()
        .gap(9.)
        .padding(12.)
        .radius(8.)
        .fill(c(t.ink).alpha(0.1))
        .child(label(format!("Enable {}?", plugin.name), 14., 600., t.text).wrap());
    if let Some(other) = host.current(plugin.slot)
        && other != plugin.id
    {
        prompt = prompt.child(
            label(
                format!(
                    "This replaces “{other}” in the {}.",
                    plugin.slot.label().to_lowercase()
                ),
                13.,
                500.,
                t.waiting,
            )
            .wrap(),
        );
    }
    if !plugin.builtin {
        let path = host.root.join(&plugin.id).join("ui.rn");
        prompt = prompt.child(mono(path.display().to_string(),12.,t.muted).wrap_anywhere())
            .child(label("Trust this local script and edits to this version. It can display session fields and add navigation buttons. Only enable code you trust.",13.,400.,t.text).wrap());
    }
    let id = plugin.id.clone();
    prompt.child(
        row()
            .w_full()
            .gap(8.)
            .child(
                controls::pill(t, "extension-cancel", "Cancel", false)
                    .on_press(|s: &mut State| s.extensions.pending = None),
            )
            .child(
                controls::pill(
                    t,
                    "extension-allow",
                    if plugin.builtin {
                        "Replace"
                    } else {
                        "Trust and enable"
                    },
                    true,
                )
                .on_press(move |s: &mut State| s.extensions.toggle(&id, true)),
            ),
    )
}

fn card(s: &State, pkg: &Package, compact: bool) -> El {
    let host = &s.extensions;
    let t = &s.theme;
    let mut meta = vec![if pkg.builtin { "Built in" } else { "Local" }];
    if !pkg.version.is_empty() {
        meta.extend([pkg.version.as_str(), pkg.slot.label()]);
    }
    if !pkg.builtin {
        meta.push(&pkg.id);
    }
    let item = Entry {
        name: &pkg.name,
        description: &pkg.description,
        active: host.enabled(pkg),
        meta: meta.join("  ·  "),
        icon: match pkg.slot {
            Slot::Toolbar => "lanes",
            Slot::Statusbar => "rows",
        },
        error: pkg.error.as_deref().or_else(|| host.issue(pkg)),
    };
    let id = pkg.id.clone();
    let mut switch = item
        .switch(t, format!("extension-toggle-{id}"), "Rune UI")
        .on_press(move |s: &mut State| s.extensions.toggle(&id, false));
    if pkg.error.is_some() {
        switch = switch.inert().opacity(0.5);
    }
    let view_source = pkg.error.is_none().then(|| {
        let package = pkg.clone();
        let mut btn = row()
            .key(format!("extension-source-{}", pkg.id))
            .role("button")
            .label(format!("Open source for {}", pkg.name))
            .focusable(true)
            .center()
            .h(29.)
            .px(8.)
            .radius(7.)
            .gap(6.)
            .fill(c(t.button))
            .hover(c(t.hover))
            .child(icon(
                if pkg.builtin { "doc" } else { "pencil" },
                14.,
                t.muted,
            ))
            .on_press(move |s: &mut State, tx: &mut Tx| source::open(s, Some(&package), tx));
        if !compact {
            btn = btn.child(label("Source", 12., 500., t.muted));
        }
        btn
    });
    let mut card = item.card(
        t,
        format!("extension-{}", pkg.id),
        compact,
        switch,
        view_source,
    );
    if host.pending.as_ref() == Some(pkg) {
        card = card.child(permission(s, pkg));
    }
    card
}

pub(super) fn list(s: &State, query: &str, compact: bool) -> Option<El> {
    let host = &s.extensions;
    let t = &s.theme;
    let matches: Vec<_> = host
        .packages
        .iter()
        .filter(|pkg| {
            query.is_empty()
                || [&pkg.id, &pkg.name, &pkg.description, pkg.slot.label()]
                    .iter()
                    .any(|value| value.to_lowercase().contains(query))
        })
        .collect();
    if matches.is_empty() && host.error.is_none() && !query.is_empty() {
        return None;
    }
    let detail = if host.bundled_only {
        "Bundled only"
    } else if s.sample {
        "Preview in this window"
    } else {
        "On this computer"
    };
    let mut heading = heading(t, "Rune plugins", if compact { "" } else { detail });
    if !host.bundled_only {
        heading = heading.child(spring()).child(
            row()
                .key("extension-new")
                .role("button")
                .label("New Rune plugin")
                .focusable(true)
                .center()
                .gap(5.)
                .px(9.)
                .h(29.)
                .radius(8.)
                .hover(c(t.hover))
                .child(icon("plus", 14., t.accent))
                .child(label("New plugin", 13., 500., t.accent))
                .on_press(|s: &mut State, tx: &mut Tx| source::open(s, None, tx)),
        );
    }
    let mut list = col().w_full().gap(10.).child(heading);
    if let Some(error) = &host.error {
        list = list.child(label(error, 13., 400., t.error).wrap_anywhere());
    }
    for pkg in matches {
        list = list.child(card(s, pkg, compact));
    }
    for id in host.unmounted() {
        let id = id.to_owned();
        list = list.child(
            row()
                .w_full()
                .center_y()
                .gap(7.)
                .child(
                    label(
                        format!("“{id}” is missing or changed. Its previous approval is inactive."),
                        13.,
                        400.,
                        t.waiting,
                    )
                    .min_w(0.)
                    .grow(1.)
                    .wrap_anywhere(),
                )
                .child(
                    controls::pill(t, &format!("extension-forget-{id}"), "Forget", false)
                        .on_press(move |s: &mut State| s.extensions.forget(&id)),
                ),
        );
    }
    if !host.bundled_only {
        list = list.child(folder(t, "extension", host.root.display().to_string()));
    }
    Some(list)
}
