use super::*;

pub(super) fn load(s: &mut State) {
    let m = &mut s.settings.packages;
    m.store_serial += 1;
    let (serial, epoch) = (m.store_serial, m.epoch);
    s.request("", "storage.list", json!({}), move |s, reply, _| {
        let m = &mut s.settings.packages;
        if serial != m.store_serial || epoch != m.epoch {
            return;
        }
        match reply {
            Ok(data) if data.is_array() => m.stores = data,
            Ok(_) => m.error = Some("Invalid store catalog".into()),
            Err(e) => m.error = Some(e),
        }
    });
}

fn size(n: &Value) -> String {
    let bytes = n.as_u64().unwrap_or_default();
    if bytes >= 1_048_576 {
        format!("{:.1} MiB", bytes as f64 / 1_048_576.)
    } else if bytes >= 1024 {
        format!("{} KiB", bytes.div_ceil(1024))
    } else {
        format!("{bytes} B")
    }
}

pub(super) fn when(n: &Value) -> String {
    n.as_i64()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map_or_else(
            || "Unknown".into(),
            |d| {
                d.with_timezone(&chrono::Local)
                    .format("%d %b %Y %H:%M")
                    .to_string()
            },
        )
}

fn scope(s: &State, store: &Value) -> String {
    let project = text(&store["workspace"]);
    let name = s
        .projects
        .iter()
        .find(|p| p.id == project && s.machine(&p.id).is_empty())
        .map_or(project, |p| &p.name);
    let machine = s
        .machines
        .iter()
        .find(|m| m.key.is_empty())
        .map_or("Primary", |m| &m.name);
    format!("{machine}  ·  {name}")
}

fn preview(s: &mut State, tx: &mut Tx, params: Value) {
    request(s, tx, "storage.previewDelete", params, |s, data, tx| {
        let store = &data["store"];
        let backups = entries(&store["backups"])
            .map(|b| format!("{}  ·  {}", text(&b["id"]), size(&b["bytes"])))
            .collect::<Vec<_>>()
            .join("\n");
        let (title, affected) = match data["backupId"].as_str() {
            Some(id) => ("Delete this backup?", format!("Backup   {id}")),
            None => (
                "Delete this database and its backups?",
                format!(
                    "Backups   {}\n{backups}",
                    entries(&store["backups"]).count()
                ),
            ),
        };
        s.settings.packages.pending = Some(Review {
            title: title.into(),
            method: "storage.delete",
            detail: format!(
                "{}  ·  {}\n{}\nMachine   {}\nWorkspace   {}\nStore   {}\n{}\n\n{} bytes will be removed permanently. Project files and other stores stay intact.",
                text(&store["plugin"]),
                text(&store["name"]),
                scope(s, store),
                text(&store["machine"]),
                text(&store["workspace"]),
                text(&store["id"]),
                affected,
                data["bytes"]
            ),
            params: json!({"confirmation":data}),
            destructive: true,
        });
        tx.scroll_to("settings-content", 0., 0.);
    });
}

fn remove(s: &State, store: &Value, backup: Option<&Value>) -> El {
    let params = json!({"id":store["id"],"backupId":backup.map(|b|&b["id"])});
    let id = backup.unwrap_or(store);
    controls::pill(
        &s.theme,
        &format!("store-delete-{}", text(&id["id"])),
        "Delete",
        false,
    )
    .on_press(move |s: &mut State, tx: &mut Tx| preview(s, tx, params.clone()))
}

fn card(s: &State, store: &Value, compact: bool) -> El {
    let t = &s.theme;
    let id = text(&store["id"]);
    let active = store["state"] == "active";
    let backups = entries(&store["backups"]).count();
    let mut group = controls::group(t)
        .key(format!("store-{id}"))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(9.)
                .child(icon("cube", 18., t.accent))
                .child(
                    label(
                        format!("{}  /  {}", text(&store["plugin"]), text(&store["name"])),
                        15.,
                        600.,
                        t.text,
                    )
                    .grow(1.)
                    .min_w(0.)
                    .truncate(),
                )
                .child(label(
                    text(&store["state"]),
                    12.,
                    500.,
                    if active { t.idle } else { t.dim },
                )),
        )
        .child(label(scope(s, store), 13., 500., t.muted).wrap())
        .child(
            label(
                format!(
                    "Schema v{}   ·   {}   ·   {} backups",
                    store["version"],
                    size(&store["bytes"]),
                    backups
                ),
                12.,
                450.,
                t.dim,
            )
            .wrap(),
        )
        .child(label(
            format!("Last used   {}", when(&store["lastUsed"])),
            12.,
            400.,
            t.dim,
        ));
    if let Some(problem) = store["problem"].as_str() {
        group = group.child(label(problem, 13., 400., t.error).wrap());
    }
    let params = json!({"id":id});
    let mut actions = row().gap(7.).center_y().child(
        controls::pill(t, &format!("store-backup-{id}"), "Back up", false).on_press(
            move |s: &mut State, tx: &mut Tx| {
                request(s, tx, "storage.backup", params.clone(), |s, _, _| {
                    s.notice = Some("Backup created".into());
                    load(s);
                });
            },
        ),
    );
    if !active {
        actions = actions.child(remove(s, store, None));
    } else if !compact {
        actions = actions.child(
            label(
                "Disable this package to restore or delete its data.",
                12.,
                400.,
                t.dim,
            )
            .shrink()
            .wrap(),
        );
    }
    group = group.child(actions);
    for backup in entries(&store["backups"]) {
        let key = text(&backup["id"]);
        let params = json!({"id":id,"revision":store["revision"],"backupId":key});
        let detail = format!(
            "{} · {} · {}\nRestore schema v{} from {}. Saturn will keep a backup of the current data. Enable a compatible package version after restoring.",
            text(&store["plugin"]),
            text(&store["name"]),
            scope(s, store),
            backup["version"],
            when(&backup["created"])
        );
        let mut buttons = row().gap(6.).center_y();
        if !active {
            buttons = buttons.child(
                controls::pill(t, &format!("store-restore-{key}"), "Restore", false).on_press(
                    move |s: &mut State, tx: &mut Tx| {
                        s.settings.packages.pending = Some(Review {
                            title: "Restore this backup?".into(),
                            detail: detail.clone(),
                            method: "storage.restore",
                            params: params.clone(),
                            destructive: false,
                        });
                        tx.scroll_to("settings-content", 0., 0.);
                    },
                ),
            );
        }
        let info = label(
            format!(
                "{}   ·   v{}   ·   {}",
                when(&backup["created"]),
                backup["version"],
                size(&backup["bytes"])
            ),
            12.,
            450.,
            t.muted,
        )
        .wrap();
        let line = if compact {
            col().child(info)
        } else {
            row().center_y().child(info.grow(1.).min_w(0.))
        };
        group = group.child(el().w_full().h(1.).fill(c(t.divider))).child(
            line.w_full()
                .gap(8.)
                .child(buttons.child(remove(s, store, Some(backup)))),
        );
    }
    portable(s, store, group)
}

pub(super) fn render(s: &State, width: f32) -> El {
    let m = &s.settings.packages;
    let t = &s.theme;
    let mut body = col().w_full().gap(11.).child(
        row()
            .w_full()
            .center_y()
            .gap(8.)
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .child(label("Managed databases", 16., 600., t.text))
                    .child(
                        label(
                            "Private stores and backups on the primary machine",
                            12.,
                            400.,
                            t.dim,
                        )
                        .wrap(),
                    ),
            )
            .child(
                controls::pill(t, "storage-refresh", "Refresh", false).on_press(
                    |s: &mut State, tx: &mut Tx| {
                        load(s);
                        tx.request_poll();
                    },
                ),
            ),
    );
    if m.stores.is_null() {
        return body.child(label("Reading storage…", 13., 400., t.dim));
    }
    if entries(&m.stores).next().is_none() {
        return body.child(controls::group(t).child(label("No managed data yet",14.,600.,t.text))
            .child(label("When a package creates a database, its project, size and backups appear here. Markdown files stay in your project.",13.,400.,t.muted).wrap()));
    }
    for store in entries(&m.stores) {
        body = body.child(card(s, store, width < 540.));
    }
    body
}

fn transfer(s: &mut State, tx: &mut Tx, mut params: Value, title: String) {
    request(
        s,
        tx,
        "storage.previewImport",
        params.clone(),
        move |s, data, tx| {
            let conflicts = entries(&data["conflicts"]).count();
            let skipped = names(&data["skippedFields"]);
            let details = format!(
                "{} records   ·   {} existing   ·   {} after import\nSkipped fields   {}\nConflicts   {}",
                data["records"],
                data["before"],
                data["after"],
                if skipped.is_empty() { "None" } else { &skipped },
                conflicts
            );
            if conflicts > 0 {
                let examples = entries(&data["conflicts"])
                    .take(3)
                    .map(|row| format!("Row {}  ·  {}", row["row"], text(&row["reason"])))
                    .collect::<Vec<_>>()
                    .join("\n");
                s.settings.packages.error = Some(format!(
                    "{details}\n{examples}\nThe preview left both stores unchanged."
                ));
            } else {
                params["confirmation"] = data;
                s.settings.packages.pending = Some(Review {
                    title,
                    detail: format!(
                        "{details}\nThe source stays available. Switch providers separately."
                    ),
                    method: "storage.import",
                    params,
                    destructive: false,
                });
            }
            tx.scroll_to("settings-content", 0., 0.);
        },
    );
}

fn portable(s: &State, store: &Value, mut body: El) -> El {
    let t = &s.theme;
    let id = text(&store["id"]);
    for format in entries(&store["formats"]).filter(|f| f["export"] == true) {
        let name = text(&format["name"]);
        let version = &format["version"];
        let key = format!("{id}-{name}-{version}");
        let mut section = col()
            .w_full()
            .gap(7.)
            .child(el().w_full().h(1.).fill(c(t.divider)));
        let query = json!({"id":id,"format":name,"version":version});
        section = section.child(
            row()
                .w_full()
                .gap(5.)
                .center_y()
                .child(
                    mono(format!("{name} v{version}"), 12., t.muted)
                        .min_w(0.)
                        .grow(1.)
                        .truncate(),
                )
                .child(
                    controls::pill(t, &format!("export-{key}"), "Copy JSON", false).on_press(
                        move |s: &mut State, tx: &mut Tx| {
                            request(s, tx, "storage.export", query.clone(), |s, data, tx| {
                                tx.copy(&data.to_string());
                                s.notice = Some("Export copied to your clipboard".into());
                            });
                        },
                    ),
                ),
        );
        for dest in entries(&s.settings.packages.stores).filter(|d| {
            d["id"] != store["id"]
                && entries(&d["formats"])
                    .any(|f| f["name"] == name && f["version"] == *version && f["import"] == true)
        }) {
            let dest_id = text(&dest["id"]);
            let params = json!({"sourceId":id,"id":dest_id,"format":name,"version":version});
            let destination = format!("{}  ·  {}", text(&dest["plugin"]), scope(s, dest));
            let title = format!(
                "Copy {name} from {} ({}) to {destination}?",
                text(&store["plugin"]),
                scope(s, store)
            );
            section = section.child(
                controls::pill(
                    t,
                    &format!("transfer-{key}-{dest_id}"),
                    &format!("Preview transfer to {destination}"),
                    false,
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    transfer(s, tx, params.clone(), title.clone())
                }),
            );
        }
        body = body.child(section);
    }
    body
}
