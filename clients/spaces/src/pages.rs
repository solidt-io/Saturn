//! Only the member transport and the window chrome differ between this
//! client and an authenticated shared workspace inside Saturn.
use crate::{
    Appearance, Exit, Member, Resource, State, preferences, requests,
    style::{c, icon, label, mono, spring, surface},
};
use anyhow::{Result, ensure};
use rune_ui::{
    Color, Cx, El, Key, KeyEvent, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row, secret_input,
    text_input,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

#[path = "../../../prototypes/rune/src/pages/controls.rs"]
mod controls;
use controls::*;
// Private sample stores and extension proposal functions belong to the
// integrated client. Neither is reachable through this member-only host.
#[allow(dead_code, unused_imports)]
#[path = "../../../prototypes/rune/src/pages/docs.rs"]
mod docs;
pub(crate) use docs::open_link;
#[cfg(target_arch = "wasm32")]
pub(super) fn clear_picker() {
    docs::clear_picker();
}
mod spaces;
pub(super) use spaces::{focus, join};

#[derive(Default)]
pub(super) struct Pages {
    docs: docs::Docs,
    pub(super) spaces: spaces::Spaces,
    next: u64,
    #[cfg(target_arch = "wasm32")]
    page_hash: Option<u64>,
}

pub(super) fn dirty(s: &State) -> bool {
    docs::dirty(s) || spaces::dirty(s)
}

pub(super) fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let changed = docs::tick(s, now, tx);
    if !s.pages.spaces.docs {
        spaces::poll(s, now, tx);
    }
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(page) = docs::visible_page(s)
            && page != s.pages.page_hash
        {
            let path = page.map_or_else(|| "/".into(), |id| format!("/#page-{id}"));
            let _ = tx.replace_url(&path);
            s.pages.page_hash = page;
        }
        if s.pages.spaces.docs {
            return docs::watch_import(s, tx) || changed;
        }
    }
    changed
}

pub(super) fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.pages.spaces.docs {
        docs::key(s, event, tx)
    } else if event.is_command('f') {
        tx.focus("shared-search", false);
        true
    } else {
        spaces::key(s, event, tx)
    }
}

fn login(s: &State) -> El {
    let t = &s.theme;
    let form = &s.login;
    let mut card = panel(t)
        .key("spaces-login")
        .w(430.)
        .max_w_frac(0.94)
        .padding(25.)
        .gap(11.)
        .fill(c(t.elevated))
        .radius(17.)
        .child(row().w_full().child(icon("wiki", 28., t.accent)))
        .child(label("Join your team", 24., 650., t.text))
        .child(note(
            t,
            "Use your member key to open shared issues and documents.",
        ))
        .child(el().h(3.))
        .child(label("Server", 13., 600., t.text));
    if cfg!(target_arch = "wasm32") || form.busy {
        card = card.child(
            label(&form.address.text, 13., 500., t.muted)
                .key("spaces-server")
                .w_full()
                .h(34.)
                .px(10.)
                .py(7.)
                .fill(c(t.side))
                .radius(8.)
                .truncate(),
        );
    } else {
        card = card.child(
            input(t, "spaces-server", "Server address", &form.address, |s| {
                &mut s.login.address
            })
            .w_full()
            .on_submit(|_: &mut State, tx: &mut Tx| tx.focus("spaces-member-key", false)),
        );
    }
    card = card.child(label("Member key", 13., 600., t.text));
    if !form.busy {
        card = card.child(
            secret_input(&form.key, TextStyle::new(13., 400.).lh(19.))
                .key("spaces-member-key")
                .label("Member key")
                .color(c(t.text))
                .placeholder("Paste your member key", c(t.dim))
                .w_full()
                .h(36.)
                .px(10.)
                .py(7.)
                .radius(8.)
                .single_line()
                .fill(c(t.side))
                .border(1., c(t.border))
                .on_secret_edit(|s: &mut State| &mut s.login.key)
                .on_submit(State::connect),
        );
    }
    if let Some(error) = &form.error {
        card = card.child(
            label(error, 13., 500., t.error)
                .key("spaces-error")
                .role("alert")
                .wrap(),
        );
    }
    card = card.child(note(
        t,
        "Your key stays in this window until you sign out or close it.",
    ));
    card = card.child(if form.busy {
        label("Connecting…", 14., 500., t.accent)
            .key("spaces-busy")
            .h(38.)
    } else {
        primary(t, "spaces-connect", "globe", "Connect")
            .w_full()
            .h(38.)
            .center()
            .on_press(State::connect)
    });
    flex(
        col()
            .key("spaces-signin")
            .w_full()
            .center()
            .scroll(ScrollSpec::default()),
    )
    .child(card)
}

fn close(s: &mut State) {
    if matches!(s.exit.take(), Some(Exit::Quit)) {
        s.cancel_quit = true;
    }
}

fn logout(s: &State) -> El {
    let t = &s.theme;
    let (caption, action) = if matches!(s.exit, Some(Exit::Logout)) {
        ("Sign out?", "Sign out")
    } else {
        ("Discard unsaved changes?", "Discard and close")
    };
    let actions = line()
        .w_full()
        .child(spring())
        .child(button(t, "spaces-cancel", "Cancel", false).on_press(close))
        .child(primary(t, "spaces-confirm", "check", action).on_press(State::leave));
    dialog(
        t,
        "spaces-logout",
        caption,
        note(
            t,
            "Unsaved changes will be discarded. Requests already sent may finish on the server.",
        ),
        actions,
        close,
    )
}

pub(super) fn render(s: &State, cx: &mut Cx<State>) -> El {
    let t = &s.theme;
    let narrow = cx.window_width() < 720.;
    let joined = s.member.is_some();
    let mut bar = line()
        .key("spaces-bar")
        .w_full()
        .h(52.)
        .px(16.)
        .fill(c(t.side).alpha(0.62))
        .child(icon("wiki", 19., t.accent))
        .child(flex(
            label(
                if joined && narrow {
                    "Spaces"
                } else {
                    "Saturn Spaces"
                },
                15.,
                650.,
                t.text,
            )
            .truncate(),
        ))
        .child(
            button(
                t,
                "spaces-theme",
                if s.light { "Dark theme" } else { "Light theme" },
                false,
            )
            .on_press(State::theme),
        );
    if joined {
        bar = bar.child(
            button(t, "spaces-signout", "Sign out", false)
                .on_press(|s: &mut State| s.exit = Some(Exit::Logout)),
        );
    }
    let body = if joined {
        spaces::render(s, narrow)
    } else {
        login(s)
    };
    let backdrop = if joined {
        surface(t)
    } else {
        crate::style::rail(t)
    };
    let mut root = backdrop
        .key("spaces")
        .w_full()
        .h_full()
        .min_h(0.)
        .min_w(0.)
        .child(bar)
        .child(rule(t))
        .child(body);
    if let Some(notice) = &s.notice {
        root = root.child(
            label(notice, t.small_font, 500., t.text)
                .key("spaces-notice")
                .role("status")
                .pin(None, None, Some(18.), Some(18.))
                .padding(12.)
                .radius(9.)
                .fill(c(t.selected)),
        );
    }
    if let Some(modal) = crate::chat::markdown::modal(s, cx) {
        root = root.child(modal);
    }
    if s.exit.is_some() {
        root = root.child(logout(s));
    }
    root
}

#[cfg(target_arch = "wasm32")]
pub(super) fn on_url_change(s: &mut State, url: &str, tx: &mut Tx) {
    if s.member.is_none() {
        return;
    }
    let target = url::Url::parse(url)
        .ok()
        .and_then(|u| u.fragment().and_then(preferences::page_id));
    if s.pages.page_hash == target {
        return;
    }
    // Browser-driven navigation can happen while an issue dialog is open.
    // Reconcile the address with the page actually shown after a failed
    // read, cancelled discard prompt or blocked navigation.
    s.pages.page_hash = target;
    tx.request_poll();
    let Some(page) = target else { return };
    if s.exit.is_some() || !s.pages.spaces.docs && spaces::dirty(s) {
        s.notice = Some("Finish your current edit before opening this link.".into());
        return;
    }
    s.pages.spaces.docs = true;
    docs::open_initial(s, page, tx);
}
