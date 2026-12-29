use super::*;

pub(super) fn list(s: &State, t: Ink, mut view: El) -> El {
    let tools = &s.tools;
    let query = tools.query.text.trim().to_lowercase();
    let mut count = 0;
    match tools.screen {
        Screen::Threads => {
            view = view.child(search(s, t, "Search title, project or branch"));
            let Some(machine) = s.current() else {
                return view;
            };
            let mut list = machine
                .sessions
                .values()
                .filter(|v| !v.archived && v.fields.get("settledAt").is_none_or(Value::is_null))
                .collect::<Vec<_>>();
            list.sort_by_key(|row| std::cmp::Reverse(row.last_activity));
            for thread in list {
                let target = machine.machine.session(&thread.id);
                let name = machine
                    .projects
                    .get(&thread.project_id)
                    .map_or("Project", |p| &p.name);
                let detail = format!(
                    "{} · {} · {}",
                    name,
                    thread.view,
                    thread.branch.as_deref().unwrap_or(&thread.status)
                );
                if !query.is_empty()
                    && !format!("{} {}", thread.title, detail)
                        .to_lowercase()
                        .contains(&query)
                {
                    continue;
                }
                count += 1;
                if count > tools.limit {
                    continue;
                }
                let chat = thread.view == "chat";
                let can_switch =
                    thread.agent.is_some() && !matches!(thread.kind.as_str(), "shell" | "terminal");
                if chat || can_switch {
                    view = view.child(entry(
                        &format!("thread-result-{count}"),
                        &thread.title,
                        &detail,
                        t,
                        move |s, tx| {
                            tx.blur();
                            if chat {
                                s.open(target.clone())
                            } else {
                                s.tools.confirm = Some(Confirm::View(target.session.clone()));
                            }
                        },
                    ));
                } else {
                    view = view.child(
                        card(t)
                            .child(title(&thread.title, t))
                            .child(muted(&detail, t))
                            .child(hint("Open the terminal on desktop", t)),
                    );
                }
            }
        }
        Screen::Settled => {
            view = view
                .child(search(s, t, "Search titles and summaries"))
                .child(button(
                    "settled-search",
                    "Search settled threads",
                    t,
                    true,
                    |s, tx| {
                        tx.blur();
                        s.reload_tools(true);
                    },
                ));
            for hit in rows(&tools.data) {
                let row = &hit["session"];
                if row["settledAt"].is_null() {
                    continue;
                }
                count += 1;
                if count > tools.limit {
                    continue;
                }
                let mut tile = card(t)
                    .child(title(field(row, "title"), t))
                    .child(hint(date(&row["settledAt"]), t));
                if let Some(text) = hit["snippet"].as_str() {
                    tile = tile.child(muted(text, t));
                }
                if row["summaryPath"].as_str().is_some_and(|s| !s.is_empty()) {
                    let item = row.clone();
                    tile = tile.child(button(
                        &format!("continue-{count}"),
                        "Continue with summary",
                        t,
                        false,
                        move |s, _| s.continue_session(&item),
                    ));
                }
                view = view.child(tile);
            }
        }
        Screen::History => {
            view = view.child(search(s, t, "Search saved conversations"));
            if let Some(m) = s.machine.as_ref() {
                view = view.child(hint(format!("{} · Hub copies", s.label(m)), t));
            }
            for row in rows(&tools.data) {
                let title = field(row, "title");
                if !query.is_empty() && !title.to_lowercase().contains(&query) {
                    continue;
                }
                count += 1;
                if count > tools.limit {
                    continue;
                }
                let hint = if row["excluded"] == true {
                    "Excluded · Resume saving".into()
                } else {
                    date(&row["at"])
                };
                let item = row.clone();
                view = view.child(entry(
                    &format!("history-{count}"),
                    title,
                    &hint,
                    t,
                    move |s, _| s.replay(item.clone()),
                ));
            }
        }
        Screen::Replay => {
            view = view
                .child(title(field(&tools.selection, "title"), t))
                .child(hint(
                    format!("Read only · {}", date(&tools.detail["at"])),
                    t,
                ));
            let items = rows(&tools.detail["items"]);
            for item in items.iter().take(tools.limit) {
                if matches!(field(item, "kind"), "user" | "assistant") {
                    view = view.child(
                        card(t)
                            .child(hint(
                                if item["kind"] == "user" {
                                    "You"
                                } else {
                                    "Assistant"
                                },
                                t,
                            ))
                            .child(
                                line(field(item, "text"), 16., t.text)
                                    .selectable(true)
                                    .wrap_anywhere(),
                            ),
                    );
                }
            }
            if tools.detail["items"].is_array() {
                view = view.child(button(
                    "history-remove",
                    "Delete Hub copy",
                    t,
                    false,
                    |s, _| s.tools.confirm = Some(Confirm::Exclude(true)),
                ));
            }
            count = items.len();
        }
        _ => (),
    }
    more(s, t, count, view)
}

pub(super) fn settings(s: &State, t: Ink, mut view: El) -> El {
    let prefs = &s.saved.preferences;
    let mut themes = choices("themes");
    for (name, key) in [("System", ""), ("Light", "light"), ("Dark", "dark")] {
        themes = themes.child(button(
            &format!("theme-{key}"),
            name,
            t,
            prefs.theme == key,
            move |s, _| {
                s.saved.preferences.theme = key.into();
                s.persist();
            },
        ));
    }
    let mut languages = choices("languages");
    for (name, key) in [("Auto", ""), ("Dansk", "da"), ("English", "en")] {
        languages = languages.child(button(
            &format!("language-{key}"),
            name,
            t,
            prefs.language == key,
            move |s, _| {
                s.saved.preferences.language = key.into();
                s.persist();
            },
        ));
    }
    view = view
        .child(title("Appearance", t))
        .child(themes)
        .child(toggle(
            "compact",
            "Compact conversations",
            t,
            prefs.compact,
            |s, _| {
                s.saved.preferences.compact ^= true;
                s.persist();
            },
        ))
        .child(toggle(
            "tools-visible",
            "Show tool calls",
            t,
            !prefs.hide_tools,
            |s, _| {
                s.saved.preferences.hide_tools ^= true;
                s.persist();
            },
        ))
        .child(toggle(
            "reasoning-visible",
            "Show reasoning",
            t,
            !prefs.hide_reasoning,
            |s, _| {
                s.saved.preferences.hide_reasoning ^= true;
                s.persist();
            },
        ))
        .child(title("While the agent works", t))
        .child(choices("queue-mode")
            .child(button("wait-default", "Machine", t, prefs.steer.is_none(), |s,_| {
                s.saved.preferences.steer=None;
                s.persist();
            }))
            .child(button("wait-queue", "Queue", t, prefs.steer==Some(false), |s,_| {
                s.saved.preferences.steer=Some(false);
                s.persist();
            }))
            .child(button("wait-steer", "Steer", t, prefs.steer==Some(true), |s,_| {
                s.saved.preferences.steer=Some(true);
                s.persist();
            })))
        .child(hint("Queue waits for the current turn. Steer interrupts it first. Switching chats or reconnecting pauses delivery.",t))
        .child(title("Voice language", t))
        .child(languages);
    if cfg!(any(target_os = "android", target_os = "ios", test)) {
        let speech = &s.capture.languages;
        let active = crate::capture::language(&prefs.language);
        let tag = s.tools.query.text.trim().replace('_', "-");
        view = view
            .child(hint(
                if active.is_empty() {
                    "Use the phone locale and automatic server detection.".into()
                } else {
                    format!("Selected · {active}")
                },
                t,
            ))
            .child(button(
                "phone-languages",
                "Refresh phone languages",
                t,
                false,
                |s, _| s.languages(false),
            ))
            .child(search(s, t, "Search or enter a locale, e.g. de-DE"));
        if crate::capture::valid_language(&tag) {
            view = view.child(button(
                "custom-language",
                &format!("Use {tag}"),
                t,
                false,
                {
                    let tag = tag.clone();
                    move |s, tx| {
                        tx.blur();
                        s.saved.preferences.language = tag.clone();
                        s.persist();
                    }
                },
            ));
        }
        if cfg!(any(target_os = "android", test))
            && !active.is_empty()
            && !speech.installed.contains(active)
        {
            view = view.child(button(
                "download-language",
                "Request offline language pack",
                t,
                false,
                |s, _| s.languages(true),
            ));
        }
        let query = tag.to_lowercase();
        let mut count = 0;
        for locale in &speech.supported {
            if !locale.to_lowercase().contains(&query) {
                continue;
            }
            count += 1;
            if count > s.tools.limit {
                continue;
            }
            let subtitle = if speech.installed.contains(locale) {
                "Installed on device"
            } else {
                "Speech service"
            };
            view = view.child(entry(&format!("select-{locale}"), locale, subtitle, t, {
                let tag = locale.clone();
                move |s, tx| {
                    tx.blur();
                    s.saved.preferences.language = tag.clone();
                    s.persist();
                }
            }));
        }
        view = more(s, t, count, view);
    }
    view = view.child(entry(
        "settings-machines",
        "Machines and alerts",
        "Pairings, notifications and updates",
        t,
        |s, _| s.page = Page::Machines,
    ));
    if let Some(machine) = s.current() {
        view = view.child(
            card(t)
                .child(title(s.label(&machine.machine), t))
                .child(muted(
                    format!(
                        "{:?} · {}",
                        machine.connection,
                        machine
                            .hello
                            .as_ref()
                            .map_or("Unknown daemon", |hello| hello.version.as_str())
                    ),
                    t,
                ))
                .child(button("reconnect", "Reconnect", t, false, |s, _| {
                    if let Some(client) = s.machine.as_ref().and_then(|machine| s.owner(machine)) {
                        client.close();
                        s.resume(&client);
                        s.refresh();
                    }
                })),
        );
    }
    view
}
