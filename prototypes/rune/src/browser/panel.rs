use super::*;

pub(crate) fn width(s: &State, space: f32) -> f32 {
    if visible(s) {
        s.browser
            .width
            .clamp(320., (space - 360.).max(320.))
            .min(space.max(0.))
    } else {
        0.
    }
}

pub(crate) fn dock(s: &State, space: f32, group: El, overlay: bool) -> El {
    if !visible(s) {
        return group;
    }
    let width = if overlay {
        s.browser
            .width
            .clamp(320., space.max(320.))
            .min(space.max(0.))
    } else {
        width(s, space)
    };
    let grip = el()
        .key("browser-grip")
        .absolute(0., 0.)
        .h_full()
        .w(5.)
        .cursor(Cursor::ResizeColumn)
        .hover(c(s.theme.accent).alpha(0.4))
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            if d.phase == Phase::Down {
                d.data = width;
            }
            let max = if overlay { space } else { space - 360. };
            s.browser.width = if d.clicks == 2 {
                560.
            } else {
                (d.data - d.dx).clamp(320., max.max(320.))
            };
            if d.phase == Phase::Up && !d.cancelled() {
                preferences::patch(
                    s,
                    "browser_width",
                    json!(s.browser.width.round() as u32),
                    tx,
                );
            }
            tx.instant();
        });
    let content = if view::components::wraps(s, "browser") {
        render(s)
    } else {
        el()
    };
    let panel = col()
        .key("browser-slot")
        .label("Browser")
        .w(width)
        .h_full()
        .min_h(0.)
        .clip_x()
        .border_sides([0., 0., 0., 1.], c(s.theme.divider))
        .fill(c(s.theme.side))
        .child(view::components::decorate(s, "browser", content))
        .child(grip);
    group.child(if overlay {
        panel.pin(None, Some(0.), Some(0.), None)
    } else {
        panel
    })
}

pub(super) fn button(t: &Appearance, id: &str, title: &str, active: bool) -> El {
    row()
        .key(format!("browser-{id}"))
        .role("button")
        .label(title.to_owned())
        .center()
        .focusable(true)
        .h(27.)
        .gap(5.)
        .radius(7.)
        .hover(c(t.hover))
        .fill(if active {
            c(t.selected)
        } else {
            c(t.button).alpha(0.)
        })
}

pub(super) fn chip(t: &Appearance, id: &str, title: &str, active: bool) -> El {
    button(t, id, title, active)
        .px(10.)
        .radius(15.)
        .fill(c(if active { t.selected } else { t.button }))
        .border(1., c(if active { t.ink } else { t.border }))
        .child(
            label(title, 12., 500., if active { t.text } else { t.muted })
                .shrink()
                .truncate(),
        )
}

pub(super) fn tool(
    t: &Appearance,
    id: &str,
    title: &str,
    symbol: &str,
    enabled: bool,
    active: bool,
    action: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let b = button(t, id, title, active)
        .size(26., 26.)
        .radius(13.)
        .child(icon(symbol, 15., if active { t.accent } else { t.muted }));
    if enabled {
        b.on_press(action)
    } else {
        b.focusable(false).opacity(0.34)
    }
}

fn submit(s: &mut State, tx: &mut Tx) {
    let input = s.browser.address.text.clone();
    navigate(s, &input, tx)
}

fn header(s: &State) -> El {
    let b = &s.browser;
    let t = &s.theme;
    let live = b.engine.is_some();
    let ready = b.pixels.is_some() && !b.nav.loading;
    let is = |m| b.picking.as_ref().is_some_and(|p| p.tag.mode == m);
    let address = text_input(&b.address, TextStyle::new(13., 400.).lh(18.))
        .key("browser-address")
        .label("Address")
        .single_line()
        .placeholder("Search or type an address", c(t.dim))
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .h(30.)
        .py(6.)
        .px(10.)
        .radius(9.)
        .color(c(t.text))
        .fill(c(t.background))
        .caret(c(t.text), c(t.working).alpha(0.4))
        .border(
            1.,
            c(if b.address.focused {
                t.accent
            } else {
                t.border
            }),
        )
        .on_edit(|s: &mut State| &mut s.browser.address)
        .on_submit(submit)
        .on_key_preview(input::key);
    let mut bar = row()
        .key("browser-bar")
        .w_full()
        .h(43.)
        .center_y()
        .px(7.)
        .gap(2.)
        .border_sides([0., 0., 1., 0.], c(t.divider))
        .child(tool(
            t,
            "back",
            "Back",
            "back",
            b.nav.back,
            false,
            |s, _| s.browser.send(Command::History(-1)),
        ))
        .child(tool(
            t,
            "forward",
            "Forward",
            "forward",
            b.nav.forward,
            false,
            |s, _| s.browser.send(Command::History(1)),
        ))
        .child(if b.nav.loading {
            tool(t, "stop", "Stop loading", "x", live, false, |s, _| {
                s.browser.send(Command::Stop)
            })
        } else {
            tool(t, "reload", "Reload", "refresh", live, false, |s, _| {
                s.browser.send(Command::Reload)
            })
        })
        .child(address);
    if b.zoom != 100 && b.viewport[0] > 435. {
        bar = bar.child(
            chip(t, "zoom-reset", &format!("{}%", b.zoom), true)
                .on_press(|s: &mut State| s.browser.zoom(100)),
        )
    }
    bar.child(tool(
        t,
        "pick",
        "Pick an element for this session",
        "pick",
        ready,
        is(Mode::Single),
        |s, tx| pick(s, Mode::Single, tx),
    ))
    .child(tool(
        t,
        "annotate",
        "Select elements and annotate the page",
        "pencil",
        ready,
        is(Mode::Multiple),
        |s, tx| pick(s, Mode::Multiple, tx),
    ))
    .child(tool(
        t,
        "more",
        "Browser actions",
        "more",
        true,
        b.menu != Menu::Closed,
        |s, _| {
            s.browser.menu = if s.browser.menu == Menu::Closed {
                Menu::Actions
            } else {
                Menu::Closed
            };
        },
    ))
    .child(tool(
        t,
        "close",
        "Close the browser",
        "x",
        true,
        false,
        close,
    ))
}

fn find(s: &State) -> El {
    let b = &s.browser;
    let t = &s.theme;
    let text = text_input(&b.search, TextStyle::new(13., 400.).lh(18.))
        .key("browser-find")
        .label("Find on page")
        .single_line()
        .placeholder("Find on page", c(t.dim))
        .min_w(0.)
        .w(0.)
        .grow(1.)
        .h(28.)
        .px(8.)
        .py(5.)
        .radius(7.)
        .color(c(t.text))
        .fill(c(t.background))
        .caret(c(t.text), c(t.working).alpha(0.4))
        .border(1., c(if b.found { t.border } else { t.error }))
        .on_edit(|s: &mut State| &mut s.browser.search)
        .on_submit(|s: &mut State, _: &mut Tx| input::search(s, false))
        .on_key_preview(|s: &mut State, e: &KeyEvent, tx: &mut Tx| {
            if e.key == Key::Enter && e.mods.shift {
                input::search(s, true);
                true
            } else {
                input::key(s, e, tx)
            }
        });
    row()
        .h(36.)
        .w_full()
        .center_y()
        .gap(4.)
        .px(9.)
        .child(text)
        .child(tool(
            t,
            "find-prev",
            "Previous match",
            "up",
            true,
            false,
            |s, _| input::search(s, true),
        ))
        .child(tool(
            t,
            "find-next",
            "Next match",
            "down",
            true,
            false,
            |s, _| input::search(s, false),
        ))
        .child(tool(
            t,
            "find-end",
            "Close find",
            "x",
            true,
            false,
            input::end_find,
        ))
}

fn screen(s: &State) -> El {
    let t = &s.theme;
    let b = &s.browser;
    let mut screen = col()
        .key("browser-screen")
        .label(if b.nav.title.is_empty() {
            "Web page".to_string()
        } else {
            b.nav.title.clone()
        })
        .w_full()
        .h(0.)
        .min_h(0.)
        .grow(1.)
        .center()
        .clip_soft(0.)
        .focusable(true)
        .on_layout_tx(|s: &mut State, [_, _, w, h], tx| {
            let b = &mut s.browser;
            if [w, h] != b.viewport {
                b.viewport = [w, h];
                b.resize_at = Some(tx.clock() + 0.065);
                tx.wake_at(tx.clock() + 0.066);
            }
        })
        .on_key_preview(input::page_key)
        .on_paste(input::paste);
    if let Some(frame) = &b.pixels {
        screen = screen
            .pixels(frame)
            .on_drag(input::drag)
            .on_pointer_move_local(|s: &mut State, e, tx| input::hover(s, e.x, e.y, tx))
            .on_wheel(input::wheel);
        if let Some(p) = &b.picking {
            let [w, h] = b.viewport;
            for (i, pick) in p.picks.iter().enumerate() {
                let [x, y, dx, dy] = pick.rect;
                screen = screen.child(
                    col()
                        .absolute(x * w, y * h)
                        .size(dx * w, dy * h)
                        .border(2., c(0xc02648))
                        .child(
                            row()
                                .size(22., 22.)
                                .radius(11.)
                                .fill(c(0xc02648))
                                .center()
                                .child(label((i + 1).to_string(), 12., 600., 0xffffff)),
                        )
                        .inert(),
                );
            }
        }
    } else if b.nav.loading {
        screen = screen
            .child(icon("globe", 29., t.dim))
            .child(label("Opening page…", 13., 400., t.muted).mt(12.))
    } else {
        screen=screen.child(col().w_full().max_w(340.).px(22.).gap(11.).items_center()
            .child(icon("globe",31.,t.accent))
            .child(label("Search or enter an address",15.,600.,t.text))
            .child(label("Open local links beside your session. Pick an element or mark up a screenshot to add feedback to your draft.",13.,400.,t.muted).wrap())
            .child(chip(t,"open-html","Preview a local HTML file",false).on_press(static_html::file)))
    }
    screen
}

fn status(s: &State) -> El {
    let t = &s.theme;
    let b = &s.browser;
    let mut line = row()
        .w_full()
        .h(34.)
        .center_y()
        .px(9.)
        .gap(6.)
        .border_sides([1., 0., 0., 0.], c(t.divider));
    if let Some(p) = &b.picking {
        let text = match p.tag.mode {
            Mode::Multiple => format!("{} / 12 selected · click again to remove", p.picks.len()),
            Mode::Single => "Pick an element to capture it".into(),
            Mode::Screenshot => "Capturing page…".into(),
            Mode::Inspect => "Pick an element to inspect".into(),
        };
        line = line
            .child(label(text, 12., 500., t.accent).shrink().truncate())
            .child(spring())
            .child(
                chip(t, "cancel-pick", "Cancel", false)
                    .on_press(|s: &mut State| s.browser.cancel()),
            );
        if p.tag.mode == Mode::Multiple {
            line = line.child(
                chip(t, "review", "Draw and review", true).on_press(|s: &mut State| capture(s)),
            );
        }
        return line;
    }
    let title = if b.nav.loading {
        "Loading…"
    } else if b.nav.title.is_empty() {
        "Saturn browser"
    } else {
        &b.nav.title
    };
    let secure = b.nav.url.starts_with("https://");
    line.child(tool(
        t,
        "site",
        "Site permissions",
        if secure { "lock" } else { "globe" },
        b.origin().is_some(),
        false,
        |s, _| s.browser.menu = Menu::Permissions,
    ))
    .child(
        label(title, 12., 400., t.muted)
            .min_w(0.)
            .shrink()
            .truncate(),
    )
    .child(spring())
    .child(tool(
        t,
        "shot",
        "Review a screenshot",
        "camera",
        b.pixels.is_some() && !b.nav.loading,
        false,
        |s, tx| pick(s, Mode::Screenshot, tx),
    ))
    .child(tool(
        t,
        "devtools",
        "Developer tools",
        "inspector",
        b.engine.is_some(),
        b.inspector != Inspector::Closed,
        |s, _| {
            let next = if s.browser.inspector == Inspector::Closed {
                Inspector::Elements
            } else {
                Inspector::Closed
            };
            s.browser.inspect(next);
        },
    ))
}

fn item(
    t: &Appearance,
    id: &str,
    title: &str,
    glyph: &str,
    enabled: bool,
    action: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let b = button(t, id, title, false)
        .w_full()
        .h(32.)
        .px(9.)
        .gap(8.)
        .child(icon(glyph, 14., t.muted))
        .child(label(title, 13., 400., t.text))
        .child(spring());
    if enabled {
        b.on_press(move |s: &mut State, tx: &mut Tx| {
            s.browser.menu = Menu::Closed;
            action(s, tx)
        })
    } else {
        b.focusable(false).opacity(0.4)
    }
}

fn menu(s: &State) -> El {
    let b = &s.browser;
    let t = &s.theme;
    let close = |s: &mut State, _: &mut Tx| s.browser.menu = Menu::Closed;
    let menu = col()
        .key("browser-menu")
        .role("menu")
        .label("Browser actions")
        .focusable(true)
        .modal_tx(true, close)
        .pin(None, Some(6.), Some(40.), None)
        .w(270.)
        .max_h((b.viewport[1] + 24.).max(146.))
        .scroll(ScrollSpec::default())
        .padding(6.)
        .radius(12.)
        .fill(c(t.elevated))
        .border(1., c(t.border));
    let live = b.engine.is_some();
    if b.menu == Menu::Permissions {
        let Some(origin) = b.origin() else {
            return menu.child(label("No site permissions", 13., 400., t.muted));
        };
        let granted = b.permissions.get(&origin).cloned().unwrap_or_default();
        let mut menu=menu.gap(5.).padding(10.)
            .child(label("Site permissions",14.,600.,t.text))
            .child(label(&origin,12.,400.,t.accent).wrap())
            .child(label("Blocked unless allowed here. Changes last until the browser closes. Your system may impose further limits.",12.,400.,t.muted).wrap());
        for (name, permission, glyph) in [
            ("Camera", "videoCapture", "camera"),
            ("Microphone", "audioCapture", "microphone"),
            ("Location", "geolocation", "globe"),
            ("Notifications", "notifications", "volume"),
        ] {
            let allowed = granted.iter().any(|g| g == permission);
            let mut next = granted.clone();
            if allowed {
                next.retain(|p| p != permission)
            } else {
                next.push(permission.into())
            }
            let site = origin.clone();
            menu = menu.child(
                button(t, permission, name, allowed)
                    .h(32.)
                    .w_full()
                    .px(6.)
                    .child(icon(glyph, 14., t.muted))
                    .child(label(name, 13., 400., t.text))
                    .child(spring())
                    .child(label(
                        if allowed { "Allowed" } else { "Blocked" },
                        12.,
                        500.,
                        if allowed { t.accent } else { t.muted },
                    ))
                    .on_press(move |s: &mut State| {
                        s.browser.send(Command::Grant(site.clone(), next.clone()))
                    }),
            )
        }
        return menu.child(chip(t, "permissions-done", "Done", false).on_press(close));
    }
    menu.child(
        row()
            .h(34.)
            .w_full()
            .gap(7.)
            .center_y()
            .px(6.)
            .child(label("Zoom", 13., 500., t.text))
            .child(spring())
            .child(tool(
                t,
                "zoom-out",
                "Zoom out",
                "minus",
                b.zoom > 30,
                false,
                |s, _| s.browser.step(-1),
            ))
            .child(
                chip(t, "zoom-home", &format!("{}%", b.zoom), false)
                    .on_press(|s: &mut State| s.browser.zoom(100)),
            )
            .child(tool(
                t,
                "zoom-in",
                "Zoom in",
                "plus",
                b.zoom < 300,
                false,
                |s, _| s.browser.step(1),
            )),
    )
    .child(item(
        t,
        "find-action",
        "Find on page",
        "search",
        live,
        input::find,
    ))
    .child(item(
        t,
        "copy-url",
        "Copy address",
        "copy",
        live,
        |s, tx| tx.copy(&s.browser.nav.url),
    ))
    .child(item(
        t,
        "external",
        "Open in your browser",
        "out",
        b.origin().is_some(),
        |s, tx| {
            if let Ok(url) = address::web(&s.browser.nav.url)
                && let Err(e) = tx.open_url(url.as_str())
            {
                s.browser.error(e.to_string())
            }
        },
    ))
    .child(item(
        t,
        "inspect",
        "Inspect the page",
        "pick",
        live,
        |s, tx| pick(s, Mode::Inspect, tx),
    ))
    .child(item(
        t,
        "permissions",
        "Site permissions",
        "lock",
        b.origin().is_some(),
        |s, _| s.browser.menu = Menu::Permissions,
    ))
    .child(item(
        t,
        "html-file",
        "Preview local HTML",
        "doc",
        true,
        static_html::file,
    ))
    .child(item(
        t,
        "settings",
        "Browser settings",
        "gear",
        true,
        |s, tx| preferences::open(s, "browser", tx),
    ))
}

fn inspector(s: &State) -> El {
    let b = &s.browser;
    let t = &s.theme;
    let mut tabs = row().w_full().h(35.).center_y().gap(3.);
    for (name, id) in [
        ("Elements", Inspector::Elements),
        ("Console", Inspector::Console),
        ("Requests", Inspector::Requests),
    ] {
        tabs = tabs.child(
            button(t, &format!("inspect-{name}"), name, b.inspector == id)
                .px(8.)
                .child(label(
                    name,
                    12.,
                    500.,
                    if id == b.inspector { t.text } else { t.muted },
                ))
                .on_press(move |s: &mut State| s.browser.inspect(id)),
        );
    }
    tabs = tabs.child(spring());
    tabs = if b.inspector == Inspector::Elements {
        tabs.child(tool(
            t,
            "inspect-select",
            "Choose element",
            "pick",
            true,
            false,
            |s, tx| pick(s, Mode::Inspect, tx),
        ))
    } else {
        tabs.child(tool(
            t,
            "inspect-clear",
            "Clear developer log",
            "trash",
            true,
            false,
            |s, _| s.browser.logs.clear(),
        ))
    };
    tabs = tabs.child(tool(
        t,
        "inspect-close",
        "Close developer tools",
        "x",
        true,
        false,
        |s, _| s.browser.inspect(Inspector::Closed),
    ));
    let mut body = col()
        .key("browser-inspector-body")
        .w_full()
        .h(0.)
        .min_h(0.)
        .grow(1.)
        .gap(9.)
        .px(4.)
        .scroll(ScrollSpec::default());
    if b.inspector == Inspector::Elements {
        if let Some(item) = &b.element {
            body = body
                .child(
                    label(&item.selector, 13., 600., t.accent)
                        .wrap()
                        .selectable(true),
                )
                .child(mono(&item.html, 12., t.text).wrap().selectable(true))
                .child(
                    mono(item.css.replace("; ", ";\n"), 12., t.muted)
                        .wrap()
                        .selectable(true),
                );
        } else {
            body = body
                .child(
                    label(
                        "Choose an element to see its selector, markup and computed styles.",
                        13.,
                        400.,
                        t.muted,
                    )
                    .wrap(),
                )
                .child(
                    chip(t, "inspect-element", "Pick element", true)
                        .self_start()
                        .on_press(|s: &mut State, tx: &mut Tx| pick(s, Mode::Inspect, tx)),
                );
        }
    } else {
        let category = if b.inspector == Inspector::Requests {
            "Requests"
        } else {
            "Console"
        };
        let mut count = 0;
        for (_, message) in b.logs.iter().rev().filter(|(k, _)| *k == category) {
            body = body.child(mono(message, 12., t.text).wrap().selectable(true));
            count += 1;
        }
        if count == 0 {
            body = body.child(
                label(
                    "Recording while tools are open. Reload the page to see earlier events.",
                    13.,
                    400.,
                    t.muted,
                )
                .wrap(),
            );
        }
    }
    col()
        .key("browser-inspector")
        .w_full()
        .h(226.)
        .min_h(88.)
        .shrink()
        .px(7.)
        .pb(6.)
        .border_sides([1., 0., 0., 0.], c(t.divider))
        .fill(c(t.background))
        .child(tabs)
        .child(body)
}

fn alerts(s: &State) -> Option<El> {
    let b = &s.browser;
    let t = &s.theme;
    let line = row()
        .w_full()
        .center_y()
        .gap(5.)
        .px(8.)
        .py(5.)
        .fill(c(t.panel));
    let note = |text: &str, color: u32| {
        label(text, 12., 400., color)
            .w(0.)
            .min_w(0.)
            .grow(1.)
            .wrap()
    };
    if let Some(&(epoch, node, multiple)) = b.file_request.as_ref() {
        let origin = b.origin().unwrap_or_else(|| "This page".into());
        return Some(
            line.child(note(&format!("Share files with {origin}?"), t.text))
                .child(
                    chip(t, "file-cancel", "Cancel", false)
                        .on_press(|s: &mut State| s.browser.file_request = None),
                )
                .child(chip(t, "file-allow", "Choose", true).on_press(
                    move |s: &mut State, tx: &mut Tx| {
                        if s.browser.nav.epoch != epoch
                            || s.browser.file_request.take() != Some((epoch, node, multiple))
                        {
                            return;
                        }
                        let serial = s.browser.serial;
                        let options = rune_ui::FileDialogOptions {
                            title: format!("Share with {origin}"),
                            ..Default::default()
                        };
                        let chosen = move |s: &mut State,
                                           result: Result<
                            Option<Vec<std::path::PathBuf>>,
                            String,
                        >| {
                            if s.browser.nav.epoch != epoch
                                || s.browser.serial != serial
                                || !visible(s)
                            {
                                return;
                            }
                            match result {
                                Ok(Some(paths)) => {
                                    s.browser.send(Command::ChooseFiles(epoch, node, paths))
                                }
                                Err(e) => s.browser.error(e),
                                _ => {}
                            }
                        };
                        if multiple {
                            tx.open_files(options, move |s: &mut State, r, _| {
                                chosen(s, r.map_err(|e| e.to_string()))
                            })
                        } else {
                            tx.open_file(options, move |s: &mut State, r, _| {
                                chosen(
                                    s,
                                    r.map(|opt| opt.map(|path| vec![path]))
                                        .map_err(|e| e.to_string()),
                                )
                            })
                        }
                    },
                )),
        );
    }
    if let Some(download) = b.downloads.front() {
        let prompt = format!(
            "{} · {} KiB from {}",
            download.name,
            download.bytes.div_ceil(1024),
            download.origin
        );
        let mut line = line.child(note(&prompt, t.text));
        for (allow, name) in [(false, "Discard"), (true, "Save")] {
            let id = download.id.clone();
            line = line.child(chip(t, &format!("download-{name}"), name, allow).on_press(
                move |s: &mut State| {
                    if s.browser.downloads.front().is_some_and(|d| d.id == id) {
                        s.browser.downloads.pop_front();
                        s.browser.send(Command::Download(id.clone(), allow));
                    }
                },
            ))
        }
        return Some(line);
    }
    if let Some(url) = &b.popup {
        return Some(
            line.child(note(
                &format!("Open {} here?", address::public(url)),
                t.text,
            ))
            .child(
                chip(t, "popup-block", "Dismiss", false)
                    .on_press(|s: &mut State| s.browser.popup = None),
            )
            .child(
                chip(t, "popup-open", "Open", true).on_press(|s: &mut State, tx: &mut Tx| {
                    if let Some(url) = s.browser.popup.take() {
                        navigate(s, &url, tx)
                    }
                }),
            ),
        );
    }
    b.message.as_ref().map(|(text, error)| {
        line.child(note(text, if *error { t.error } else { t.muted }))
            .child(tool(
                t,
                "notice-close",
                "Dismiss browser message",
                "x",
                true,
                false,
                |s, _| s.browser.message = None,
            ))
    })
}

fn render(s: &State) -> El {
    let b = &s.browser;
    let mut panel = col()
        .key("browser")
        .w_full()
        .h_full()
        .min_h(0.)
        .child(view::components::decorate(s, "browser.toolbar", header(s)));
    if b.finding {
        panel = panel.child(find(s))
    }
    if let Some(message) = alerts(s) {
        panel = panel.child(message)
    }
    panel = panel.child(screen(s));
    if b.inspector != Inspector::Closed {
        panel = panel.child(inspector(s))
    }
    panel = panel.child(view::components::decorate(s, "browser.status", status(s)));
    if b.menu != Menu::Closed {
        panel = panel.child(menu(s))
    }
    panel
}
