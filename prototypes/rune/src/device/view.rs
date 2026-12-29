use super::*;
use crate::{
    Appearance,
    style::{c, icon, label, spring},
};
use markup::Tool;
use rune_ui::{Align, Color, Cx, El, Key, ScrollSpec, TextStyle, col, el, row, text_input};
use saturn_base::protocol::SessionView;

fn button(key: impl Into<String>, title: impl Into<String>, t: &Appearance) -> El {
    row()
        .key(key.into())
        .label(title.into())
        .role("button")
        .focusable(true)
        .center()
        .gap(6.)
        .h(26.)
        .radius(6.)
        .hover(c(t.hover))
}

fn pill(key: impl Into<String>, title: &str, t: &Appearance) -> El {
    button(key, title, t)
        .px(12.)
        .h(30.)
        .radius(15.)
        .fill(c(t.button))
        .border(1., c(t.border))
        .child(label(title, 13., 500., t.text).shrink().truncate())
}

fn tool(
    key: &str,
    name: &str,
    title: &str,
    t: &Appearance,
    enabled: bool,
    action: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let b = button(key, title, t)
        .size(24., 24.)
        .radius(12.)
        .child(icon(name, 14., t.muted));
    if enabled {
        b.on_press(action)
    } else {
        b.focusable(false).opacity(0.35)
    }
}

fn header(s: &State) -> El {
    let d = &s.device;
    let t = &s.theme;
    let live = d.current().is_some();
    let name = if let Some(e) = d.current() {
        e.title.to_owned()
    } else if let Some(avd) = &d.starting {
        format!("Starting {avd}…")
    } else {
        "No emulator".to_owned()
    };
    let pick = button("device-pick", "Pick or start an emulator", t)
        .px(8.)
        .min_w(0.)
        .shrink()
        .child(icon("device", 14., t.text))
        .child(label(name, 12.5, 400., t.text).shrink().truncate())
        .child(icon("updown", 12., t.muted))
        .on_press(|s: &mut State| s.device.menu = Menu::Devices);
    row()
        .w_full()
        .h(40.)
        .center_y()
        .gap(2.)
        .px(8.)
        .border_sides([0., 0., 1., 0.], c(t.divider))
        .child(pick)
        .child(spring())
        .child(tool(
            "device-rotate",
            "rotate",
            "Rotate",
            t,
            live,
            |s, _| input::enqueue(s, Input::Rotate),
        ))
        .child(tool("device-apps", "apps", "Apps", t, live, apps))
        .child(tool(
            "device-mark",
            "pencil",
            "Mark up a screenshot",
            t,
            live && !d.busy.contains("device.shot"),
            markup::toggle,
        ))
        .child(tool(
            "device-stop",
            "power",
            "Stop the emulator",
            t,
            live,
            |s, tx| {
                if let Some(serial) = s.device.serial.clone() {
                    stop(s, &serial, None, tx);
                }
            },
        ))
        .child(tool(
            "device-more",
            "more",
            "Emulator actions",
            t,
            true,
            |s, _| s.device.menu = Menu::More,
        ))
        .child(tool(
            "device-close",
            "x",
            "Close the emulator pane",
            t,
            true,
            |s, tx| s.dispatch("device", tx),
        ))
}

fn hint(text: impl Into<String>, color: u32) -> El {
    label(text, 12., 400., color)
        .max_w(320.)
        .w_full()
        .wrap()
        .align(Align::Center)
}

fn available(list: &List) -> impl Iterator<Item = &Avd> {
    list.avds
        .iter()
        .filter(|a| !list.running.iter().any(|e| e.avd == a.name))
}

fn avd_title(a: &Avd) -> String {
    a.api
        .as_ref()
        .map(|api| format!("{} · API {api}", a.title))
        .unwrap_or_else(|| a.title.clone())
}

fn empty(s: &State) -> El {
    let t = &s.theme;
    let d = &s.device;
    let body = col().center().gap(6.).w_full().px(8.);
    let intro = icon("device", 28., t.muted);
    if let Some(name) = &d.starting {
        return body
            .child(intro)
            .child(label(format!("Starting {name}…"), 13., 400., t.muted))
            .child(hint(
                "The first start of an emulator can take a minute.",
                t.dim,
            ));
    }
    let Some(list) = &d.list else {
        return if d.error.is_some() {
            body.child(pill("device-retry", "Look again", t).on_press(refresh))
        } else {
            body.child(hint("Looking for emulators…", t.dim))
        };
    };
    let mut body = body.child(intro);
    if list.avds.is_empty() {
        let text = list
            .problem
            .as_deref()
            .unwrap_or("There are no Android emulators on this machine.");
        body = body.child(
            label(text, 13., 400., t.muted)
                .max_w(320.)
                .w_full()
                .wrap()
                .align(Align::Center),
        );
    } else {
        body = body.child(label("Start an emulator", 13., 400., t.muted));
        for avd in available(list) {
            let name = avd.name.clone();
            body = body.child(
                pill(format!("device-start-{name}"), &avd_title(avd), t)
                    .on_press(move |s: &mut State, tx: &mut Tx| start(s, &name, tx)),
            );
        }
        if let Some(problem) = &list.problem {
            body = body.child(hint(problem, t.waiting));
        }
    }
    for e in list.running.iter().filter(|e| !e.viewable) {
        let (serial, avd) = (e.serial.clone(), e.avd.clone());
        body = body
            .child(hint(
                format!("{} runs without gRPC, so Saturn can't show it.", e.title),
                t.dim,
            ))
            .child(
                pill(format!("device-restart-{serial}"), "Restart it here", t).on_press(
                    move |s: &mut State, tx: &mut Tx| stop(s, &serial, Some(avd.clone()), tx),
                ),
            );
    }
    body=body.child(hint("You see what the agent does on it, can use it yourself and mark up a screenshot for the session. Closing the pane leaves the emulator running. The power button stops it.",t.dim));
    if list.sdk.is_none() {
        body = body.child(pill("device-set-sdk", "Set the Android SDK", t).on_press(settings));
    }
    body
}

fn screen(s: &State, emu: &Emulator) -> El {
    let d = &s.device;
    let t = &s.theme;
    let [w, h] = d.fit();
    let mut screen = el()
        .key(input::SCREEN)
        .label(format!(
            "Screen of {}. Click to tap, type to send keys.",
            emu.title
        ))
        .size(w, h)
        .clip_rounded(14.)
        .radius(14.)
        .center()
        .fill(Color::BLACK)
        .focusable(true)
        .on_drag(input::touch)
        .on_key_preview(input::key)
        .on_paste(|s: &mut State, text, _| input::enqueue(s, Input::Text(text.to_owned())))
        .on_wheel(move |s: &mut State, ev, _| {
            if ev.dy != 0. {
                input::enqueue(s, Input::Wheel(input::at(ev.x, ev.y, w, h), ev.dy / 100.));
            }
            true
        });
    if let Some(frame) = &d.frame {
        screen = screen.pixels(frame);
    }
    if !emu.booted || d.frame.is_none() {
        let msg = if !emu.booted {
            "Booting…"
        } else {
            "Connecting…"
        };
        screen = screen.child(
            row()
                .w_full()
                .h_full()
                .center()
                .fill(Color::BLACK.alpha(0.45))
                .child(label(msg, 12., 400., t.muted)),
        );
    }
    let mut nav = row().gap(28.).center();
    for (name, title, key) in [
        ("back", "Back", "GoBack"),
        ("navhome", "Home", "GoHome"),
        ("recents", "Recent apps", "AppSwitch"),
    ] {
        nav = nav.child(tool(
            &format!("device-{name}"),
            name,
            title,
            t,
            true,
            move |s, tx| {
                input::enqueue(s, Input::Key(key));
                tx.focus(input::SCREEN, false);
            },
        ));
    }
    col()
        .center()
        .gap(10.)
        .child(
            el().padding(6.)
                .radius(20.)
                .fill(c(0x0c0c0d))
                .border(1., c(t.divider))
                .child(screen),
        )
        .child(nav)
}

fn marked(s: &State, mark: &Markup) -> El {
    let t = &s.theme;
    let [w, h] = s.device.fit();
    let mut tools = row().gap(4.).center();
    for (kind, name, title) in [
        (Tool::Arrow, "arrow", "Arrow"),
        (Tool::Box, "box", "Box"),
        (Tool::Pen, "pencil", "Pen"),
    ] {
        let mut pick = tool(
            &format!("device-tool-{name}"),
            name,
            title,
            t,
            true,
            move |s, _| {
                if let Some(mark) = &mut s.device.mark {
                    mark.tool = kind;
                }
            },
        );
        if mark.tool == kind {
            pick = pick.fill(c(t.selected));
        }
        tools = tools.child(pick);
    }
    tools = tools.child(el().size(1., 16.).fill(c(t.divider)));
    for color in markup::COLORS {
        let mut swatch = button(format!("device-color-{color}"), "Colour", t)
            .size(20., 20.)
            .radius(10.)
            .fill(c(color))
            .on_press(move |s: &mut State| {
                if let Some(mark) = &mut s.device.mark {
                    mark.color = color;
                }
            });
        if mark.color == color {
            swatch = swatch.border(2., c(t.text));
        }
        tools = tools.child(swatch);
    }
    tools = tools.child(tool("device-undo", "undo", "Undo", t, true, |s, _| {
        markup::undo(s)
    }));
    let field = text_input(&mark.note, TextStyle::new(13., 400.).lh(18.))
        .key("device-note")
        .label("Note for the session")
        .placeholder("What's wrong here?", c(t.dim))
        .w_full()
        .h(52.)
        .padding(8.)
        .radius(6.)
        .fill(c(t.side))
        .color(c(t.text))
        .border(1., c(t.border))
        .caret(c(t.text), c(t.working).alpha(0.4))
        .on_edit_opt(|s: &mut State| s.device.mark.as_mut().map(|m| &mut m.note))
        .on_submit(markup::send);
    let sending = s.device.busy.contains("snapshots.write");
    let actions = row()
        .gap(6.)
        .center()
        .child(pill("device-cancel-mark", "Cancel", t).on_press(markup::toggle))
        .child(
            pill(
                "device-send",
                if sending {
                    "Sending…"
                } else {
                    "Send to session"
                },
                t,
            )
            .fill(c(t.selected))
            .on_press(markup::send),
        );
    col()
        .w_full()
        .gap(8.)
        .center()
        .child(tools)
        .child(
            el().key("device-canvas")
                .label("Annotate screenshot")
                .size(w, h)
                .pixels(&mark.pixels)
                .on_drag(markup::draw),
        )
        .child(field)
        .child(actions)
        .on_key_preview(|s: &mut State, ev, tx| match ev.key {
            Key::Command('z') => {
                markup::undo(s);
                true
            }
            Key::Escape => {
                markup::toggle(s, tx);
                true
            }
            _ => false,
        })
}

fn item(key: impl Into<String>, title: &str, t: &Appearance) -> El {
    button(key, title, t).h(30.).w_full().px(8.).child(
        label(title, 12.5, 400., t.text)
            .grow(1.)
            .shrink()
            .truncate(),
    )
}

fn choices(s: &State) -> El {
    let t = &s.theme;
    let mut list = col().w_full().gap(2.);
    if let Some(current) = &s.device.list {
        for e in &current.running {
            let serial = e.serial.clone();
            let title = if s.device.serial.as_ref() == Some(&serial) {
                format!("✓ {}", e.title)
            } else {
                e.title.clone()
            };
            let mut choice = item(format!("device-choose-{serial}"), &title, t);
            if e.viewable {
                choice = choice.child(label(&serial, 11., 400., t.dim)).on_press(
                    move |s: &mut State, tx: &mut Tx| {
                        s.device.choose(Some(serial.clone()));
                        tx.wake_at(tx.clock());
                    },
                );
            } else {
                choice = choice
                    .child(label("Can't be shown", 11., 400., t.dim))
                    .focusable(false);
            }
            list = list.child(choice);
        }
        for avd in available(current) {
            let name = avd.name.clone();
            list = list.child(
                item(
                    format!("device-start-choice-{name}"),
                    &format!("Start {}", avd_title(avd)),
                    t,
                )
                .on_press(move |s: &mut State, tx: &mut Tx| start(s, &name, tx)),
            );
        }
    }
    list.child(
        item("device-refresh", "Look again", t).on_press(|s: &mut State, tx: &mut Tx| {
            s.device.menu = Menu::Closed;
            s.device.error = None;
            refresh(s, tx);
        }),
    )
}

fn app_menu(s: &State) -> El {
    let t = &s.theme;
    let mut list = col().w_full().gap(2.);
    let Some(apps) = &s.device.apps else {
        return list.child(hint("Looking for apps…", t.dim));
    };
    if apps.project.is_empty() && apps.apks.is_empty() && apps.installed.is_empty() {
        return list.child(hint("No apps of your own on it", t.dim));
    }
    let mut used = HashSet::new();
    for app in &apps.project {
        let package = app.package.clone();
        let apk = apps
            .apks
            .iter()
            .find(|apk| apk.path.starts_with(&format!("{}/", app.dir)))
            .or_else(|| {
                if apps.project.len() == 1 {
                    apps.apks.first()
                } else {
                    None
                }
            });
        let installed = apps.installed.contains(&package);
        if installed {
            let pkg = package.clone();
            list = list.child(
                item(
                    format!("device-open-{pkg}"),
                    &format!("Open {}", app.name),
                    t,
                )
                .on_press(move |s: &mut State, tx: &mut Tx| launch(s, Some(&pkg), None, tx)),
            );
        }
        if let Some(apk) = apk {
            used.insert(&apk.path);
            let path = apk.path.clone();
            let verb = if installed { "Reinstall" } else { "Install" };
            list = list.child(
                item(
                    format!("device-install-{package}"),
                    &format!("{verb} and open {}", app.name),
                    t,
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    launch(s, Some(&package), Some(&path), tx)
                }),
            );
        } else if !installed {
            list = list.child(hint(format!("{} isn't built yet", app.name), t.dim));
        }
    }
    for (i, apk) in apps
        .apks
        .iter()
        .filter(|apk| !used.contains(&apk.path))
        .take(6)
        .enumerate()
    {
        let path = apk.path.clone();
        list = list.child(
            item(
                format!("device-apk-{i}"),
                &format!("Install {}", apk.name),
                t,
            )
            .on_press(move |s: &mut State, tx: &mut Tx| launch(s, None, Some(&path), tx)),
        );
    }
    for pkg in apps
        .installed
        .iter()
        .filter(|p| !apps.project.iter().any(|app| app.package == **p))
        .take(12)
    {
        let package = pkg.clone();
        list = list.child(
            item(format!("device-open-{package}"), &package, t)
                .on_press(move |s: &mut State, tx: &mut Tx| launch(s, Some(&package), None, tx)),
        );
    }
    list
}

fn menu(s: &State) -> El {
    let t = &s.theme;
    let d = &s.device;
    let mut more = col().gap(2.).w_full();
    if let Some(e) = d.current() {
        let serial = e.serial.clone();
        let about = format!(
            "The Android emulator {} is running as `{}`. I can see its screen.",
            e.title, serial
        );
        let id = serial.clone();
        if s.active()
            .is_some_and(|session| session.view == SessionView::Chat)
        {
            more = more.child(
                item("device-introduce", "Tell the session about it", t).on_press(
                    move |s: &mut State, tx: &mut Tx| {
                        s.device.menu = Menu::Closed;
                        crate::chat::insert(s, &about, tx);
                    },
                ),
            );
        }
        more = more
            .child(item("device-copy", "Copy the serial", t).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    s.device.menu = Menu::Closed;
                    tx.copy(id.clone());
                },
            ))
            .child(
                item("device-stop-menu", "Stop the emulator", t)
                    .on_press(move |s: &mut State, tx: &mut Tx| stop(s, &serial, None, tx)),
            );
    }
    more.child(item("device-settings", "Emulator settings", t).on_press(settings))
}

fn sdk(s: &State) -> El {
    let d = &s.device;
    let t = &s.theme;
    let sdk = d.list.as_ref().and_then(|list| list.sdk.as_deref());
    let input = text_input(&d.sdk, TextStyle::new(13., 400.).lh(18.))
        .key("device-sdk")
        .label("Android SDK")
        .placeholder(sdk.unwrap_or("~/Android/Sdk").to_owned(), c(t.dim))
        .w_full()
        .h(32.)
        .px(8.)
        .py(7.)
        .single_line()
        .radius(6.)
        .color(c(t.text))
        .fill(c(t.background))
        .caret(c(t.text), c(t.working).alpha(0.4))
        .border(1., c(if d.sdk.focused { t.accent } else { t.border }))
        .on_edit(|s: &mut State| &mut s.device.sdk)
        .on_submit(save_sdk);
    let mut body = col()
        .gap(8.)
        .w_full()
        .child(label("Android SDK", 13., 600., t.text))
        .child(
            label(
                "Leave this empty to find the SDK automatically.",
                12.,
                400.,
                t.muted,
            )
            .wrap(),
        )
        .child(input)
        .child(
            label(
                format!("Found · {}", sdk.unwrap_or("No SDK")),
                12.,
                400.,
                t.dim,
            )
            .wrap(),
        );
    if s.sample {
        body = body.child(label("Sample settings stay in memory.", 12., 400., t.dim));
    }
    if let Some(err) = &d.error {
        body = body.child(label(err, 12., 400., t.error).wrap());
    }
    body.child(
        row()
            .w_full()
            .gap(6.)
            .child(spring())
            .child(pill("device-cancel-sdk", "Cancel", t).on_press(dismiss))
            .child(pill("device-save-sdk", "Save", t).on_press(save_sdk)),
    )
}

fn dismiss(s: &mut State, _tx: &mut Tx) {
    s.device.menu = Menu::Closed;
}

fn overlay(s: &State) -> El {
    let t = &s.theme;
    let (title, items) = match s.device.menu {
        Menu::Apps => ("Apps", app_menu(s)),
        Menu::Devices => ("Emulators", choices(s)),
        Menu::Settings => ("Emulator settings", sdk(s)),
        _ => ("Emulator", menu(s)),
    };
    let panel = col()
        .key("device-popup")
        .label(title)
        .role("dialog")
        .modal_tx(true, dismiss)
        .w(290.)
        .max_w((s.device.viewport[0] - 16.).max(200.))
        .max_h((s.device.viewport[1] - 10.).max(140.))
        .fill(c(t.panel))
        .border(1., c(t.border))
        .radius(12.)
        .gap(6.)
        .padding(8.)
        .child(
            row()
                .w_full()
                .center_y()
                .pl(8.)
                .child(label(title, 13., 600., t.muted))
                .child(spring())
                .child(tool("device-dismiss", "x", "Close menu", t, true, dismiss)),
        )
        .child(items.shrink().min_h(0.).scroll(ScrollSpec {
            stick_bottom: false,
        }));
    let left = s.device.menu == Menu::Devices;
    panel.pin(left.then_some(8.), Some(42.), (!left).then_some(8.), None)
}

pub fn render(s: &State, _cx: &mut Cx<State>) -> El {
    let t = &s.theme;
    let d = &s.device;
    let content = if let Some(mark) = &d.mark {
        marked(s, mark)
    } else if let Some(emu) = d.current() {
        screen(s, emu)
    } else {
        empty(s)
    };
    let mut body = col()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .clip_rounded(0.)
        .center()
        .padding(16.)
        .gap(10.)
        .fill(c(t.background))
        .on_layout(|s: &mut State, [_, _, w, h]| s.device.viewport = [w, h])
        .child(content);
    if let Some(error) = &d.error
        && d.menu != Menu::Settings
    {
        body = body.child(
            row()
                .gap(4.)
                .center_y()
                .w_full()
                .child(hint(error, t.error).grow(1.).shrink())
                .child(tool(
                    "device-error",
                    "x",
                    "Dismiss error",
                    t,
                    true,
                    |s, _| s.device.error = None,
                )),
        );
    }
    let mut pane = col()
        .key("device-panel")
        .role("complementary")
        .label("Emulator")
        .w_full()
        .h_full()
        .border_sides([0., 0., 0., 1.], c(t.divider))
        .fill(c(t.elevated))
        .child(header(s))
        .child(body);
    if d.menu != Menu::Closed {
        pane = pane.child(overlay(s));
    }
    pane
}
