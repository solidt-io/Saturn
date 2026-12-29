use super::*;

fn workspace(s: &State) -> Option<&Project> {
    let desired = s
        .settings
        .packages
        .workspace
        .as_deref()
        .or_else(|| s.active().map(|session| session.project_id.as_str()));
    s.projects
        .iter()
        .filter(|p| s.machine(&p.id).is_empty() && p.id != "wiki")
        .min_by_key(|p| Some(p.id.as_str()) != desired)
}

fn workspace_picker(s: &State) -> El {
    let t = &s.theme;
    let selected = workspace(s).map(|p| p.id.clone());
    let mut group = controls::group(t).child(label("Project for this package", 13., 600., t.text));
    for project in s
        .projects
        .iter()
        .filter(|p| s.machine(&p.id).is_empty() && p.id != "wiki")
    {
        let id = project.id.clone();
        let on = selected.as_ref() == Some(&id);
        group = group.child(
            row()
                .w_full()
                .h(28.)
                .key(format!("package-project-{id}"))
                .role("button")
                .label(&project.name)
                .focusable(true)
                .center_y()
                .gap(8.)
                .px(8.)
                .radius(6.)
                .hover(c(t.hover))
                .child(icon(
                    if on { "check" } else { "folder" },
                    15.,
                    if on { t.accent } else { t.dim },
                ))
                .child(
                    label(&project.name, 13., 500., if on { t.text } else { t.muted }).truncate(),
                )
                .on_press(move |s: &mut State| s.settings.packages.workspace = Some(id.clone())),
        );
    }
    if selected.is_none() {
        group = group.child(label(
            "Add a project on this machine first.",
            13.,
            400.,
            t.waiting,
        ));
    }
    group
}

fn preview(s: &mut State, tx: &mut Tx, mut params: Value) {
    request(
        s,
        tx,
        "packages.preview",
        params.clone(),
        move |s, data, tx| {
            let op = text(&data["op"]);
            let m = &data["manifest"];
            let name = text(&m["name"]);
            let title = if op == "profile" {
                format!("Use the {} profile?", text(&data["profile"]))
            } else {
                format!(
                    "{} {name}?",
                    op.chars().next().map_or_else(
                        || "Apply".into(),
                        |c| format!("{}{}", c.to_uppercase(), &op[c.len_utf8()..])
                    )
                )
            };
            let detail=match op {
            "profile"=>format!("Explicit choices stay in place.\n\nActive packages\n{}",
                entries(&data["active"]).map(|a|text(&a[0])).collect::<Vec<_>>().join(", ")),
            "disable"=>"Remove commands, tools and views from this machine. Keep stored data and any sessions already started.".to_owned(),
            "uninstall"=>"Remove the installed copy, permissions and registrations. Your editable source files and retained data stay on this machine.".to_owned(),
            "pin"=>"Keep this version and stop applying local edits until you unpin it.".to_owned(),
            "unpin"=>"Allow this package to receive updates again.".into(),
            _=>{
                let mut detail=format!("{}  ·  v{}\n\nRequested permissions\n{}",text(&m["id"]),text(&m["version"]),names(&m["grants"]));
                if !names(&m["replaces"]).is_empty(){
                    detail.push_str(&format!("\n\nReplaces on this daemon\n{}\nTheir commands and tools will be unavailable. Stored data stays in place.",names(&m["replaces"])));
                }
                if let Some(path)=data["executable"].as_str() && m["provider"].is_object(){
                    let spec=&m["provider"];
                    detail.push_str(&format!("\n\nNative executable\n{path} {}\n\nThe program runs with your system permissions. Model discovery can start it and may contact the provider. A session can send prompts, selected files and workspace context.",spec["args"]));
                    let forwarded=names(&spec["env"]);
                    if !forwarded.is_empty(){detail.push_str(&format!("\n\nAdditional environment variables\n{forwarded}"));}
                    if entries(&m["grants"]).any(|g|g=="providers.mcp"){
                        detail.push_str("\n\nThis agent can use the session’s approved Saturn MCP tools.");
                    }
                }
                if let Some(pid)=data["workspace"].as_str(){
                    let name=s.projects.iter().find(|p|p.id==pid).map_or(pid,|p|&p.name);
                    detail.push_str(&format!("\n\nProject   {name}"));
                }
                for db in entries(&m["databases"]){
                    detail.push_str(&format!("\nDatabase   {}  ·  {}  ·  {} migration(s)",text(&db["name"]),text(&db["scope"]),entries(&db["migrations"]).count()));
                }
                if data["editable"]==true{
                    detail.push_str("\n\nFuture edits to Rune code in this directory will run automatically. Only enable this for code you control.");
                }
                detail
            }
        };
            params["approval"] = data["approval"].clone();
            s.settings.packages.pending = Some(Review {
                title,
                detail,
                method: "packages.apply",
                params,
                destructive: op == "uninstall",
            });
            tx.scroll_to("settings-content", 0., 0.);
        },
    );
}

fn behavior(t: &Appearance, key: String, title: &str, selected: bool, params: Value) -> El {
    controls::pill(t, &key, title, selected)
        .on_press(move |s: &mut State, tx: &mut Tx| preview(s, tx, params.clone()))
}

fn install(s: &State, p: &Value, op: &str, editable: bool) -> Value {
    let mut params = json!({"op":op,"id":p["id"],"editable":editable});
    if matches!(op, "install" | "enable" | "upgrade")
        && entries(&p["manifest"]["databases"]).any(|db| db["scope"] == "workspace")
    {
        params["workspace"] = json!(workspace(s).map(|p| &p.id));
    }
    params
}

pub(super) fn glyph(meta:&Value)->&'static str {
    match entries(&meta["views"]).next().and_then(Value::as_str) {
            Some("tasks") => "board",
            Some("review") => "branch",
            Some("wiki") => "wiki",
            Some("bots") => "sparkle",
            Some("browser") => "globe",
            Some("design") => "canvas",
            Some("services") => "terminal",
            _ if meta["provider"].is_object() => "sparkle",
            _ if meta["entry"]["workflows"].is_string() => "branch",
            _ => "cube",
        }
}

fn item(s: &State, p: &Value, compact: bool) -> El {
    let t = &s.theme;
    let meta = &p["manifest"];
    let id = text(&p["id"]);
    let name = text(&meta["name"]);
    let installed = p["installed"] == true;
    let on = p["enabled"] == true;
    let requested = p["requested"].as_bool().unwrap_or(on);
    let dot = if on { t.idle } else { t.dim };
    let category = if p["bundled"] == true {
        "Included"
    } else if installed {
        "Installed"
    } else {
        "Local source"
    };
    let version = format!(
        "{}  ·  {}{}",
        text(&meta["version"]),
        category,
        if p["pinned"] == true {
            "  ·  Pinned"
        } else if p["editable"] == true {
            "  ·  Live"
        } else {
            ""
        }
    );
    let key = id.to_owned();
    let mut line = row().w_full().gap(12.).center_y();
    if !compact {
        let glyph=glyph(meta);
        line = line.child(
            row()
                .center()
                .size(37., 37.)
                .radius(10.)
                .fill(c(t.ink).alpha(0.13))
                .child(icon(glyph, 19., t.accent)),
        );
    }
    line = line.child(
        col()
            .w(0.)
            .min_w(0.)
            .grow(1.)
            .gap(4.)
            .child(
                row()
                    .w_full()
                    .gap(8.)
                    .center_y()
                    .child(label(name, 14., 600., t.text).shrink().truncate())
                    .child(el().size(6., 6.).radius(3.).fill(c(dot))),
            )
            .child(label(version, 12., 400., t.dim).truncate()),
    );
    let details = controls::pill(t, &format!("feature-{id}-details"), "Details", false).on_press(
        move |s: &mut State, tx: &mut Tx| {
            let m = &mut s.settings.packages;
            m.selected = Some(key.clone());
            m.source = None;
            m.command = None;
            m.error = None;
            tx.scroll_to("settings-content", 0., 0.);
        },
    );
    if s.settings.packages.selected.as_deref() != Some(id) {
        line = line.child(details);
    }
    if !compact {
        let (op, title) = if !installed {
            ("install", "Install")
        } else if requested {
            ("disable", "Disable")
        } else {
            ("enable", "Enable")
        };
        line = line.child(behavior(
            t,
            format!("feature-{id}-{op}"),
            title,
            !on,
            install(s, p, op, false),
        ));
    }
    let mut card = controls::group(t)
        .key(format!("feature-{id}"))
        .child(line)
        .child(label(text(&meta["description"]), 13., 400., t.muted).wrap());
    if let Some(error) = p["error"].as_str() {
        card = card.child(label(error, 12., 400., t.error).wrap_anywhere());
    }
    if p["candidate"].is_object() {
        card = card.child(label("Update available", 12., 500., t.accent));
    }
    card
}

fn run(s: &mut State, tx: &mut Tx) {
    let m = &s.settings.packages;
    let (Some(id), Some(command)) = (&m.selected, &m.command) else {
        return;
    };
    let args: Value = match serde_json::from_str(&m.input.text) {
        Ok(args) => args,
        Err(e) => {
            s.settings.packages.error = Some(format!("Check the JSON arguments. {e}"));
            return;
        }
    };
    let project = workspace(s).map(|p| &p.id);
    let session = s
        .active()
        .filter(|row| Some(&row.project_id) == project && s.machine(&row.id).is_empty())
        .map(|r| &r.id);
    let params = json!({"id":id,"command":command,"workspace":project,"sessionId":session,"args":args,"revision":m.catalog["revision"]});
    request(s, tx, "packages.run", params, |s, data, _| {
        s.settings.packages.result = Some(serde_json::to_string_pretty(&data).unwrap_or_default());
    });
}

fn details(s: &State, p: &Value, compact: bool) -> El {
    let t = &s.theme;
    let m = &s.settings.packages;
    let meta = &p["manifest"];
    let id = text(&p["id"]).to_string();
    let back = controls::pill(t, "feature-all", "All features", false)
        .on_press(|s: &mut State, tx: &mut Tx| select(s, Tab::Features, tx));
    let source = controls::pill(t, "feature-source", "Source", m.source.is_some()).on_press(
        move |s: &mut State, tx: &mut Tx| {
            if s.settings.packages.source.take().is_none() {
                request(s, tx, "packages.inspect", json!({"id":id}), |s, data, _| {
                    s.settings.packages.source = Some(data["source"]["files"].clone());
                });
            }
        },
    );
    let mut body = col()
        .w_full()
        .gap(11.)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(6.)
                .child(back)
                .child(spring())
                .child(source),
        )
        .child(item(s, p, true));
    if let Some(files) = m.source.as_ref().and_then(Value::as_object) {
        for (file, code) in files {
            let code = text(code).to_owned();
            let copy = code.clone();
            body = body.child(
                controls::group(t)
                    .child(
                        row()
                            .w_full()
                            .gap(8.)
                            .center_y()
                            .child(mono(file, 13., t.accent).grow(1.).min_w(0.).truncate())
                            .child(
                                controls::pill(t, &format!("copy-code-{file}"), "Copy", false)
                                    .on_press(move |_: &mut State, tx: &mut Tx| tx.copy(&copy)),
                            ),
                    )
                    .child(mono(code, 12., t.muted).wrap_anywhere()),
            );
        }
        return body;
    }
    let installed = p["installed"] == true;
    let enabled = p["enabled"] == true;
    let requested=p["requested"].as_bool().unwrap_or(enabled);
    let mut group = controls::group(t)
        .child(label("Permissions", 14., 600., t.text))
        .child(mono(names(&meta["grants"]), 12., t.muted).wrap_anywhere());
    if let Some(winner)=p["replacedBy"].as_str() && requested{
        group=group.child(label(format!("Replaced by {winner}. Your original settings and data are retained."),13.,450.,t.waiting).wrap());
    }
    if meta["provider"].is_object(){
        let spec=&meta["provider"];
        group=group.child(label("Agent program",13.,600.,t.text))
            .child(mono(p["executable"].as_str().unwrap_or_else(||text(&spec["program"])),12.,t.muted).wrap_anywhere())
            .child(label(names(&spec["capabilities"]),13.,400.,t.muted).wrap())
            .child(label("Enable only if you trust this adapter and executable. Review each new version here.",13.,450.,t.waiting).wrap());
    }
    if entries(&meta["views"]).next().is_some() {
        group = group.child(label(
            format!("Views   {}", names(&meta["views"])),
            13.,
            400.,
            t.muted,
        ));
    }
    if let Some(aliases) = meta["aliases"].as_object().filter(|a| !a.is_empty()) {
        group = group
            .child(label("Registered operations", 13., 600., t.text))
            .child(
                mono(
                    aliases.keys().cloned().collect::<Vec<_>>().join("   "),
                    12.,
                    t.muted,
                )
                .wrap_anywhere(),
            );
    }
    body = body.child(group);
    let has_projects = entries(&meta["databases"]).any(|db| db["scope"] == "workspace");
    if has_projects {
        body = body.child(workspace_picker(s));
    }
    let mut controls_row = row().w_full().gap(7.).center_y();
    let op = if !installed {
        "install"
    } else if requested {
        "disable"
    } else {
        "enable"
    };
    let title = if !installed {
        "Install"
    } else if requested {
        "Disable"
    } else {
        "Enable"
    };
    controls_row = controls_row.child(behavior(
        t,
        "feature-toggle".into(),
        title,
        !enabled,
        install(s, p, op, false),
    ));
    if installed {
        let pin = if p["pinned"] == true { "unpin" } else { "pin" };
        controls_row = controls_row.child(behavior(
            t,
            "feature-pin".into(),
            if pin == "pin" { "Pin" } else { "Unpin" },
            false,
            install(s, p, pin, false),
        ));
        if p["candidate"].is_object() && pin == "pin" {
            controls_row = controls_row.child(behavior(
                t,
                "feature-upgrade".into(),
                "Update",
                true,
                install(s, p, "upgrade", p["editable"] == true),
            ));
        }
        if p["rollback"] == true && !compact {
            controls_row = controls_row.child(behavior(
                t,
                "feature-back".into(),
                "Roll back",
                false,
                install(s, p, "rollback", false),
            ));
        }
    }
    body = body.child(controls_row);
    if p["bundled"] != true && p["pinned"] != true {
        let watch = installed && p["editable"] == true;
        let mut row = row().gap(8.).center_y();
        if !meta["provider"].is_object(){row=row.child(behavior(
            t,
            "feature-editable".into(),
            if watch {
                "Stop live edits"
            } else {
                "Allow live edits"
            },
            false,
            install(s, p, if installed { "upgrade" } else { "install" }, !watch),
        ));}
        if installed {
            row = row.child(behavior(
                t,
                "feature-uninstall".into(),
                "Uninstall",
                false,
                install(s, p, "uninstall", false),
            ));
        }
        body = body.child(row);
    }
    if enabled
        && has_projects
        && let Some(project) = workspace(s)
        && !entries(&p["workspaces"]).any(|w| w == &project.id)
    {
        body = body.child(behavior(
            t,
            "feature-grant-project".into(),
            "Enable for this project",
            true,
            install(s, p, "enable", false),
        ));
    }
    if !installed {
        for receipt in entries(&m.catalog["retained"]).filter(|r| r["id"] == p["id"]) {
            let mut action = install(s, p, "install", false);
            action["reconnect"] = receipt["identity"].clone();
            body = body.child(behavior(
                t,
                format!("feature-retained-{}", text(&receipt["identity"])),
                "Reconnect retained data",
                false,
                action,
            ));
        }
    }
    if enabled && p["commands"].is_array() {
        let mut section = controls::group(t).child(label("Commands", 14., 600., t.text));
        for cmd in entries(&p["commands"]) {
            let command = text(&cmd["id"]).to_owned();
            let on = m.command.as_ref() == Some(&command);
            section = section.child(
                controls::pill(
                    t,
                    &format!("feature-command-{command}"),
                    text(&cmd["label"]),
                    on,
                )
                .on_press(move |s: &mut State| {
                    let m = &mut s.settings.packages;
                    m.command = Some(command.clone());
                    m.result = None;
                    m.error = None;
                    m.input = TextEdit::new("{}".to_string());
                }),
            );
        }
        if m.command.is_some() {
            section = section
                .child(label("Arguments in JSON", 12., 500., t.dim))
                .child(
                    text_input(&m.input, TextStyle::new(13., 400.))
                        .key("package-arguments")
                        .label("Command arguments")
                        .h(78.)
                        .padding(10.)
                        .radius(7.)
                        .fill(c(t.code))
                        .color(c(t.text))
                        .on_edit(|s: &mut State| &mut s.settings.packages.input),
                )
                .child(controls::pill(t, "package-run", "Run command", true).on_press(run));
            if let Some(result) = &m.result {
                section = section.child(mono(result, 12., t.muted).wrap_anywhere());
            }
        }
        body = body.child(section);
    }
    body
}

pub(super) fn render(s: &State, width: f32) -> El {
    let t = &s.theme;
    let m = &s.settings.packages;
    let compact = width < 480.;
    if let Some(id) = &m.selected
        && let Some(p) = entries(&m.catalog["packages"]).find(|p| p["id"] == *id)
    {
        return details(s, p, compact);
    }
    let profile = text(&m.catalog["profile"]);
    let count = entries(&m.catalog["packages"])
        .filter(|p| p["enabled"] == true)
        .count();
    let mut line = row().w_full().center_y().gap(7.);
    if !compact {
        line = line.child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(3.)
                .child(label("Daemon profile", 15., 600., t.text))
                .child(label(format!("{count} features enabled"), 12., 400., t.dim)),
        );
    }
    for (name, title) in [("standard", "Standard"), ("minimal", "Minimal")] {
        let active = profile == name;
        let item = behavior(
            t,
            format!("feature-profile-{name}"),
            title,
            active,
            json!({"op":"profile","profile":name}),
        );
        line = line.child(if active { item.inert() } else { item });
    }
    let mut body = col()
        .w_full()
        .gap(10.)
        .child(controls::group(t).child(line))
        .child(
            row()
                .w_full()
                .gap(10.)
                .center_y()
                .px(10.)
                .h(38.)
                .fill(c(t.side).alpha(0.7))
                .radius(9.)
                .border(1., c(t.border))
                .child(icon("search", 16., t.muted))
                .child(
                    text_input(&m.filter, TextStyle::new(13., 400.))
                        .key("feature-filter")
                        .label("Filter daemon packages")
                        .single_line()
                        .h(32.)
                        .grow(1.)
                        .min_w(0.)
                        .py(7.)
                        .color(c(t.text))
                        .placeholder("Filter features…", c(t.dim))
                        .on_edit(|s: &mut State| &mut s.settings.packages.filter),
                )
                .child(
                    row()
                        .size(26., 26.)
                        .center()
                        .key("feature-refresh")
                        .role("button")
                        .focusable(true)
                        .label("Refresh packages")
                        .child(icon("refresh", 15., t.muted))
                        .on_press(|s: &mut State, tx: &mut Tx| {
                            refresh(s);
                            tx.request_poll();
                        }),
                ),
        );
    if m.catalog["recovery"] == true {
        return body.child(
            label(
                "The daemon started with --no-rune. Core session controls remain available.",
                13.,
                400.,
                t.waiting,
            )
            .wrap(),
        );
    }
    for issue in entries(&m.catalog["diagnostics"]) {
        body = body.child(label(text(issue), 12., 400., t.error).wrap_anywhere());
    }
    let query = m.filter.text.to_lowercase();
    let mut matches = 0;
    for installed in [false, true] {
        let mut started = false;
        for package in entries(&m.catalog["packages"]).filter(|p| p["installed"] == installed) {
            let meta = &package["manifest"];
            if !["name", "id", "description"]
                .iter()
                .any(|key| text(&meta[*key]).to_lowercase().contains(&query))
            {
                continue;
            }
            if !started {
                body = body.child(
                    label(
                        if installed {
                            "Installed"
                        } else {
                            "Available on this machine"
                        },
                        14.,
                        600.,
                        t.text,
                    )
                    .pt(7.),
                );
                started = true;
            }
            body = body.child(item(s, package, compact));
            matches += 1;
        }
    }
    if matches == 0 {
        body = body.child(label("No matching packages", 13., 400., t.dim));
    }
    body
}
