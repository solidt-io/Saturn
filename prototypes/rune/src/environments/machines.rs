use super::*;

// Store the same icon strings as the desktop. The stock Rune font bundle
// lacks color emoji, so draw the closest native icon for these presets.
const ICONS: [(&str, &str); 16] = [
    ("🖥️", "laptop"),
    ("💻", "keyboard"),
    ("🗄️", "box"),
    ("🛰️", "globe"),
    ("☁️", "sync"),
    ("🏠", "navhome"),
    ("🐧", "terminal"),
    ("🍎", "phone"),
    ("🦀", "bug"),
    ("🚀", "out"),
    ("🧪", "cpu"),
    ("🔥", "sparkle"),
    ("🌙", "clock"),
    ("🪐", "logo"),
    ("⚡", "bolt"),
    ("🐳", "cube"),
];

pub(super) fn hosts(s: &State) -> Vec<Host> {
    if s.sample {
        return [
            ("", "thor", 47.),
            ("odin", "odin", 19.),
            ("freja", "freja", 7.),
        ]
        .into_iter()
        .map(|(key, name, cpu)| Host {
            key: key.into(),
            name: name.into(),
            online: true,
            cpu: Some(cpu),
            version: Some("0.1.0".into()),
            url: if key.is_empty() {
                String::new()
            } else {
                format!("ws://{name}.example.test")
            },
            ..Default::default()
        })
        .collect();
    }
    s.machines
        .iter()
        .map(|m| Host {
            key: m.key.clone(),
            name: m.name.clone(),
            online: m.online,
            ..Default::default()
        })
        .collect()
}

pub(super) fn endpoint(url: &str) -> String {
    // Only the address belongs in this dialog, never credentials or URL params.
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    match scheme {
        "ws" | "wss" | "http" | "https" => format!("{scheme}://{host}"),
        _ => host.to_owned(),
    }
}

pub(super) fn load(s: &mut State) {
    if s.sample {
        return;
    }
    request(s, "", "app.get", json!({}), |s, result, _| {
        if let Ok(data) = result {
            apply(s, &data);
        }
    });
    request(s, "", "machines.list", json!({}), |s, result, _| {
        let Ok(Value::Array(rows)) = result else {
            return;
        };
        for row in rows {
            if let Some(host) = s
                .environments
                .hosts
                .iter_mut()
                .find(|h| !h.key.is_empty() && row["name"] == h.key)
            {
                host.url = endpoint(row["url"].as_str().unwrap_or_default());
                host.icon = row["icon"].as_str().map(str::to_owned);
                host.error = row["error"].as_str().map(str::to_owned);
            }
        }
    });
    let keys = s
        .environments
        .hosts
        .iter()
        .filter(|h| h.online)
        .map(|h| h.key.clone())
        .collect::<Vec<_>>();
    for machine in keys {
        for method in ["hello", "usage.get"] {
            let key = machine.clone();
            request(s, &machine, method, json!({}), move |s, result, _| {
                let Some(host) = s.environments.hosts.iter_mut().find(|h| h.key == key) else {
                    return;
                };
                if let Ok(value) = result {
                    if method == "hello" {
                        host.version =
                            value["version"]
                                .as_str()
                                .map(|v| match value["commit"].as_str() {
                                    Some(commit) => format!(
                                        "{v} ({})",
                                        commit.chars().take(7).collect::<String>()
                                    ),
                                    None => v.to_owned(),
                                });
                    } else {
                        host.cpu = value["machine"]["cpu"].as_f64();
                    }
                }
            });
        }
    }
}

pub(super) fn apply(s: &mut State, data: &Value) {
    s.environments.icons =
        serde_json::from_value(data["machine_icons"].clone()).unwrap_or_default();
}

fn pick(s: &mut State, machine: &str, value: &str) {
    let ui = &mut s.environments;
    if ui.saving {
        return;
    }
    let mut icons = ui.icons.clone();
    if value.is_empty() {
        icons.remove(machine);
    } else {
        icons.insert(machine.to_string(), value.chars().take(8).collect());
    }
    ui.editing = None;
    if s.sample {
        ui.icons = icons;
        return;
    }
    ui.saving = true;
    ui.errors.remove("app.set");
    request(
        s,
        "",
        "app.set",
        json!({"patch":crate::settings::sparse(json!({"machine_icons":icons}))}),
        |s, result, _| {
            s.environments.saving = false;
            match result {
                Ok(data) => apply(s, &data),
                Err(message) => {
                    s.environments.errors.insert("app.set".into(), message);
                }
            }
        },
    );
}

fn selected<'a>(s: &'a State, h: &'a Host) -> &'a str {
    s.environments
        .icons
        .get(&h.name)
        .map(String::as_str)
        .or(h.icon.as_deref())
        .unwrap_or(ICONS[0].0)
}
fn glyph(value: &str, size: f32, color: u32) -> El {
    if let Some((_, ico)) = ICONS.iter().find(|(k, _)| *k == value) {
        icon(ico, size, color)
    } else {
        label(value, size, 400., color).shrink().truncate()
    }
}
pub(super) fn machine_icon(s: &State, h: &Host) -> El {
    glyph(selected(s, h), 16., s.theme.text)
}

fn picker(s: &State, h: &Host) -> El {
    let t = &s.theme;
    let mut content = row()
        .w_full()
        .pl(54.)
        .pr(12.)
        .pb(10.)
        .center_y()
        .gap(2.)
        .flex_wrap();
    for (i, (value, _)) in ICONS.iter().enumerate() {
        let name = h.name.clone();
        let mut choice = button(format!("machines-choice-{i}"), value, t)
            .size(28., 28.)
            .child(glyph(value, 16., t.muted))
            .on_press(move |s: &mut State| pick(s, &name, value));
        if selected(s, h) == *value {
            choice = choice.fill(c(t.selected)).border(1., c(t.space));
        }
        content = content.child(choice);
    }
    let name = h.name.clone();
    let reset = name.clone();
    content
        .child(
            field(
                t,
                "machines-custom",
                "Any emoji",
                &s.environments.custom,
                "Other",
            )
            .w(70.)
            .on_edit(|s: &mut State| &mut s.environments.custom)
            .on_submit(move |s: &mut State, _| {
                let text = s.environments.custom.text.trim().to_owned();
                if !text.is_empty() {
                    pick(s, &name, &text);
                }
            }),
        )
        .child(
            button("machines-reset", "Reset", t)
                .px(8.)
                .child(label("Reset", 12., 400., t.muted))
                .on_press(move |s: &mut State| pick(s, &reset, "")),
        )
}

pub(super) fn view(s: &State) -> El {
    if let Some(dialog) = manage::dialog(s) {
        return dialog;
    }
    let t = &s.theme;
    let ui = &s.environments;
    let local = ui
        .hosts
        .iter()
        .find(|h| h.key.is_empty())
        .and_then(|h| h.version.as_ref());
    let mut list = col().w_full().border(1., c(t.divider)).radius(13.);
    for (index, h) in ui.hosts.iter().enumerate() {
        let name = h.name.clone();
        let editing = ui.editing.as_ref() == Some(&name);
        let mut description = if h.key.is_empty() {
            "This machine".to_string()
        } else if h.url.is_empty() {
            h.key.clone()
        } else {
            h.url.clone()
        };
        if let Some(version) = &h.version {
            description.push_str(&format!(" · Saturn {version}"));
        }
        let status = if h.online {
            h.cpu.map_or_else(
                || "Connected".into(),
                |cpu| format!("Connected · {cpu:.0}% CPU"),
            )
        } else {
            "Offline".to_owned()
        };
        let mut line = row()
            .w_full()
            .px(12.)
            .py(8.)
            .center_y()
            .gap(10.)
            .child(
                button(
                    format!("machines-icon-{index}"),
                    &format!("Change icon for {name}"),
                    t,
                )
                .size(32., 32.)
                .fill(c(if editing { t.selected } else { t.elevated }))
                .child(machine_icon(s, h))
                .on_press(move |s: &mut State| {
                    s.environments.placement_editor = None;
                    s.environments.editing = (!editing).then(|| name.clone());
                    s.environments.custom.replace_text("");
                }),
            )
            .child(
                col()
                    .grow(1.)
                    .shrink()
                    .min_w(0.)
                    .child(label(&h.name, 13., 500., t.text).truncate())
                    .child(label(description, 11.5, 400., t.muted).truncate()),
            );
        if local.zip(h.version.as_ref()).is_some_and(|(a, b)| a != b) {
            line = line.child(label("Other version", 11., 400., t.waiting));
        }
        line = line.child(
            row()
                .gap(6.)
                .center_y()
                .child(el().size(7., 7.).radius(4.).fill(c(if h.online {
                    t.idle
                } else {
                    t.offline
                })))
                .child(label(status, 12., 400., t.muted)),
        );
        if index > 0 {
            line = line.border_sides([1., 0., 0., 0.], c(t.divider));
        }
        if let Some(toggle) = placement::toggle(s, h, index) {
            line = line.child(toggle);
        }
        if !s.sample && !h.key.is_empty() {
            line = manage::actions(line, h, index, t);
        }
        list = list.child(line.key(format!("machines-host-{index}")));
        if !h.online
            && let Some(message) = &h.error
        {
            list = list.child(label(message, 12., 400., t.error).wrap().pl(54.).pb(8.));
        }
        if editing {
            list = list.child(picker(s, h).key("machines-picker"));
        } else if let Some(options) = placement::editor(s, h) {
            list = list.child(options);
        }
    }
    col()
        .w_full()
        .gap(12.)
        .child(title("Machines", t))
        .child(intro(
            "Click a machine icon to change it. Use the CPU button to set limits for automatic chats.",
            t,
        ))
        .child(list)
        .child(manage::links(s))
        .child(
            row()
                .w_full()
                .gap(8.)
                .center_y()
                .child(
                    pill("machines-history", "Hub history", t, false, false)
                        .on_press(|s: &mut State, tx: &mut Tx| open(s, "hub.history", tx)),
                )
                .child(spring())
                .child(
                    pill("machines-environments", "Environments…", t, false, false).on_press(
                        |s: &mut State, tx: &mut Tx| {
                            close(s, tx);
                            s.dispatch("settings:environments", tx);
                        },
                    ),
                )
                .child(done(t)),
        )
}

#[cfg(test)]
mod tests {
    #[test]
    fn addresses_omit_secrets() {
        assert_eq!(
            super::endpoint("wss://token@device.example.test:4300/ws?auth=test"),
            "wss://device.example.test:4300"
        );
    }
}
