use super::*;
use panel::{chip, tool};

pub(crate) fn setup(s: &mut State) {
    s.browser.home = TextEdit::new(s.preference("browser_home"));
    s.browser.confirm_clear = false;
}

fn save_home(s: &mut State, tx: &mut Tx) {
    let value = s.browser.home.text.trim().to_owned();
    if !value.is_empty()
        && let Err(e) = address::resolve(&value, s.preference("browser_search"))
    {
        s.error = Some(e.to_string());
        return;
    }
    preferences::patch(s, "browser_home", json!(value), tx)
}

fn clear(s: &mut State, _: &mut Tx) {
    if s.browser.clearing {
        return;
    }
    if !s.browser.confirm_clear {
        s.browser.confirm_clear = true;
        return;
    }
    let Some(wake) = s.settings.layout_wake.clone() else {
        return;
    };
    s.browser.reset();
    match Engine::start(wake, root(), None) {
        Ok(engine) => {
            s.browser.engine = Some(engine);
            s.browser.clearing = true;
        }
        Err(e) => s.error = Some(e.to_string()),
    }
}

pub(crate) fn settings(s: &State) -> El {
    let t = &s.theme;
    let group = |name: &str, detail: &str| {
        col()
            .w_full()
            .gap(10.)
            .padding(14.)
            .radius(12.)
            .fill(c(t.elevated))
            .border(1., c(t.divider))
            .child(label(name, 15., 600., t.text))
            .child(label(detail, 13., 400., t.muted).wrap())
    };
    if !available(s) {
        return group(
            "Browser disabled",
            "Enable a browser provider in Plugins to use web pages beside a session.",
        );
    }
    let choice = |key: &'static str, options: &[(&'static str, &'static str)]| {
        let mut list = row().w_full().gap(6.).scroll_x();
        for &(value, title) in options {
            list = list.child(
                chip(
                    t,
                    &format!("{key}-{value}"),
                    title,
                    s.preference(key) == value,
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    preferences::patch(s, key, json!(value), tx)
                }),
            );
        }
        list
    };
    let home = text_input(&s.browser.home, TextStyle::new(13., 400.).lh(18.))
        .key("browser-home")
        .label("Home page")
        .placeholder("Start on a blank page", c(t.dim))
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .h(31.)
        .px(10.)
        .py(6.)
        .radius(7.)
        .single_line()
        .color(c(t.text))
        .caret(c(t.text), c(t.working).alpha(0.35))
        .fill(c(t.background))
        .border(
            1.,
            c(if s.browser.home.focused {
                t.accent
            } else {
                t.border
            }),
        )
        .on_edit(|s: &mut State| &mut s.browser.home)
        .on_submit(save_home);
    let zoom = s.number_preference("browser_zoom", 100).clamp(30, 300) as u32;
    let change =
        |s: &mut State, n: u32, tx: &mut Tx| preferences::patch(s, "browser_zoom", json!(n), tx);
    let mut site = group(
        "Site data",
        "Saturn stores cookies, storage and cache in a separate browser profile. Clearing it closes the browser and signs you out of all sites.",
    );
    if s.browser.clearing {
        site = site.child(label("Clearing site data…", 13., 400., t.accent));
    } else if s.browser.confirm_clear {
        site = site.child(
            row()
                .gap(6.)
                .child(
                    chip(t, "clear-cancel", "Cancel", false)
                        .on_press(|s: &mut State| s.browser.confirm_clear = false),
                )
                .child(chip(t, "clear-confirm", "Clear data for every site", true).on_press(clear)),
        );
    } else {
        site = site.child(
            chip(t, "clear", "Clear site data…", false)
                .self_start()
                .on_press(clear),
        );
    }
    col().w_full().gap(12.)
        .child(group("Open links","Choose where links in chats, terminals and code review open.")
            .child(choice("browser_links",&[("local","Local sites in Saturn"),("all","All in Saturn"),("system","System browser")])))
        .child(group("Home page","An address to load when you open the browser.")
            .child(row().w_full().center_y().gap(8.).child(home).child(chip(t,"save-home","Save",true).on_press(save_home))))
        .child(group("Search engine","Used when you enter a search in the address bar.")
            .child(choice("browser_search",&[("duckduckgo","DuckDuckGo"),("google","Google"),("kagi","Kagi"),("startpage","Startpage")])))
        .child(group("Default zoom","Set the initial zoom for a new browser.")
            .child(row().gap(12.).center_y()
                .child(tool(t,"default-out","Zoom out","minus",zoom>30,false,move|s,tx|
                    change(s,ZOOMS.into_iter().rev().find(|z|*z<zoom).unwrap_or(30),tx)))
                .child(chip(t,"default-reset",&format!("{zoom}%"),false).on_press(move|s:&mut State,tx:&mut Tx|change(s,100,tx)))
                .child(tool(t,"default-in","Zoom in","plus",zoom<300,false,move|s,tx|
                    change(s,ZOOMS.into_iter().find(|z|*z>zoom).unwrap_or(300),tx)))))
        .child(site)
        .child(label("Use the session menu to open the browser. The site button in its footer controls camera, microphone, location and notification permissions.",13.,400.,t.muted).wrap())
}
