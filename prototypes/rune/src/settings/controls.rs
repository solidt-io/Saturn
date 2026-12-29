use super::*;

pub(super) fn pill(t: &Appearance, id: &str, text: &str, on: bool) -> El {
    row()
        .key(id.to_owned())
        .label(text.to_owned())
        .role("button")
        .focusable(true)
        .center()
        .h(32.)
        .px(12.)
        .radius(17.)
        .gap(6.)
        .fill(c(if on { t.selected } else { t.button }))
        .border(1., c(if on { t.ink } else { t.border }))
        .hover(c(t.hover))
        .child(label(text, 13., 500., if on { t.text } else { t.muted }))
}

pub(super) fn section(t: &Appearance, name: &str, desc: &str) -> El {
    col()
        .w_full()
        .gap(6.)
        .pt(8.)
        .child(label(name, 15., 600., t.text))
        .child(label(desc, 13., 400., t.muted).wrap())
}

pub(super) fn group(t: &Appearance) -> El {
    col()
        .w_full()
        .radius(12.)
        .padding(14.)
        .gap(10.)
        .fill(c(t.elevated))
        .border(1., c(t.divider))
}

pub(super) fn choice(
    s: &State,
    k: &'static str,
    name: &str,
    desc: &str,
    options: &[(&'static str, &'static str)],
) -> El {
    let t = &s.theme;
    let active = s.preference(k);
    let mut list = row().w_full().gap(6.).center_y().flex_wrap();
    for &(key, title) in options {
        let control = pill(t, &format!("settings-{k}-{key}"), title, key == active)
            .on_press(move |s: &mut State, tx: &mut Tx| patch(s, k, json!(key), tx));
        list = list.child(control);
    }
    group(t).child(section(t, name, desc)).child(list)
}

pub(super) fn thread(s: &State) -> El {
    let folds = [
        ("collapsed", "Collapsed"),
        ("expanded", "Expanded"),
        ("hidden", "Hidden"),
    ];
    col()
        .w_full()
        .gap(10.)
        .child(choice(
            s,
            "send_key",
            "Send message",
            "Use the other key combination for a new line.",
            &[("enter", "Enter"), ("mod-enter", "Ctrl Enter")],
        ))
        .child(choice(
            s,
            "while_busy",
            "While an agent is working",
            "Queue the next prompt or steer the current turn.",
            &[("queue", "Queue"), ("steer", "Steer")],
        ))
        .child(choice(
            s,
            "tool_calls",
            "Tool calls",
            "Choose how tool output appears when a thread opens.",
            &folds,
        ))
        .child(choice(s,"agent_cards","Agent cards","Keep delegated agents in the conversation or count them above the composer. Requests for input stay visible.",&[("shown","Shown"),("hidden","Hidden")]))
        .child(choice(
            s,
            "reasoning",
            "Reasoning",
            "Show or fold reasoning supplied by the agent.",
            &folds,
        ))
        .child(choice(
            s,
            "chat_width",
            "Conversation width",
            "Comfortable uses the width set in your Rune layout.",
            &[
                ("narrow", "Narrow"),
                ("comfortable", "Comfortable"),
                ("wide", "Wide"),
                ("full", "Full"),
            ],
        ))
        .child(preferences::thread(s))
}

pub(super) fn link(t: &Appearance, title: &str, ico: &str, action: &str) -> El {
    button(format!("setting-link-{action}"), title, action)
        .w_full()
        .h(42.)
        .px(12.)
        .gap(10.)
        .radius(9.)
        .fill(c(t.panel))
        .child(icon(ico, 16., t.muted))
        .child(label(title, 13., 500., t.text).grow(1.).truncate())
        .child(icon("chev-r", 14., t.dim))
}

pub(super) fn general(s: &State) -> El {
    preferences::general(s)
}

pub(super) fn device(s: &State) -> El {
    let t = &s.theme;
    let field = text_input(&s.settings.sdk, TextStyle::new(13., 400.))
        .key("device-sdk")
        .label("Android SDK path")
        .single_line()
        .placeholder("Detect automatically", c(t.dim))
        .color(c(t.text))
        .on_edit(|s: &mut State| &mut s.settings.sdk)
        .h(35.)
        .w(0.)
        .grow(1.)
        .min_w(0.)
        .px(10.)
        .fill(c(t.side))
        .radius(7.)
        .border(1., c(t.divider));
    group(t)
        .child(section(
            t,
            "Android SDK",
            "Leave the field empty to discover installed tools automatically.",
        ))
        .child(row().w_full().gap(8.).center_y().child(field).child(
            pill(t, "settings-apply-sdk", "Apply", true).on_press(|s: &mut State, tx: &mut Tx| {
                patch(s, "device_sdk", json!(s.settings.sdk.text.trim()), tx)
            }),
        ))
        .child(link(t, "Show emulator panel", "device", "device"))
}

pub(super) fn terminal(s: &State) -> El {
    let t = &s.theme;
    let active_engine = crate::terminal::active_engine_name(s);
    let version = saturn_ghostty_vt::version()
        .map(|v| format!("libghostty-vt {v}"))
        .unwrap_or_else(|| "libghostty-vt unavailable in this build".into());
    let kitty = if saturn_ghostty_vt::kitty_graphics_supported() {
        "Kitty graphics enabled"
    } else {
        "Kitty graphics unavailable"
    };
    let ghostty_status = match &s.terminal_config.ghostty_loaded {
        Some(path) => format!("Imported Ghostty config from {}", path.display()),
        None if s.flag("terminal_import_ghostty") => {
            "No ~/.config/ghostty/config found — using Saturn theme defaults.".into()
        }
        None => "Ghostty config import is off — using Saturn theme and [terminal] config.".into(),
    };
    let status = format!("Active backend: {active_engine} · {version} · {kitty}");

    let import_on = s.flag("terminal_import_ghostty");
    let import_row = row()
        .w_full()
        .gap(6.)
        .center_y()
        .flex_wrap()
        .child(
            pill(t, "settings-terminal-import-on", "Import Ghostty config", import_on).on_press(
                |s: &mut State, tx: &mut Tx| patch(s, "terminal_import_ghostty", json!(true), tx),
            ),
        )
        .child(
            pill(t, "settings-terminal-import-off", "Saturn defaults only", !import_on).on_press(
                |s: &mut State, tx: &mut Tx| patch(s, "terminal_import_ghostty", json!(false), tx),
            ),
        )
        .child(
            pill(t, "settings-terminal-reload", "Reload config", false).on_press(
                |s: &mut State, _tx: &mut Tx| {
                    crate::terminal::reconfigure(s);
                    s.notice = Some("Reloaded terminal configuration.".into());
                },
            ),
        );

    let active_font = s.number_preference("terminal_font_size", 0);
    let mut sizes = row().w_full().gap(6.).center_y().flex_wrap();
    for &(sz, name) in &[
        (0, "Auto"),
        (12, "12"),
        (13, "13"),
        (14, "14"),
        (15, "15"),
        (16, "16"),
        (18, "18"),
        (20, "20"),
    ] {
        sizes = sizes.child(
            pill(t, &format!("settings-terminal-font-{sz}"), name, sz == active_font).on_press(
                move |s: &mut State, tx: &mut Tx| patch(s, "terminal_font_size", json!(sz), tx),
            ),
        );
    }

    let ext_field = text_input(&s.settings.terminal_external, TextStyle::new(13., 400.))
        .key("settings-terminal-external")
        .label("External terminal command")
        .single_line()
        .placeholder(
            "Auto-detect (ghostty, kitty, alacritty…) or e.g. ghostty --working-directory={cwd}",
            c(t.dim),
        )
        .color(c(t.text))
        .on_edit(|s: &mut State| &mut s.settings.terminal_external)
        .h(35.)
        .w(0.)
        .grow(1.)
        .min_w(0.)
        .px(10.)
        .fill(c(t.side))
        .radius(7.)
        .border(1., c(t.divider));

    col()
        .w_full()
        .gap(10.)
        .child(
            group(t)
                .child(section(t, "Terminal engine", &status))
                .child(label(ghostty_status, 12.5, 400., t.dim).wrap()),
        )
        .child(choice(
            s,
            "terminal_engine",
            "Emulation backend",
            "Ghostty (libghostty-vt) adds reflow, Kitty graphics images, OSC 8 hyperlinks, and Kitty keyboard protocol. Switch to VT100 any time without stopping running PTYs.",
            &[
                ("auto", "Auto (Ghostty)"),
                ("ghostty", "Ghostty"),
                ("vt100", "VT100 (built-in)"),
            ],
        ))
        .child(
            group(t)
                .child(section(
                    t,
                    "Ghostty configuration",
                    "Automatically inherits colors, palette, font size, cursor style, and padding from ~/.config/ghostty/config. Keys in Saturn's [terminal] section override imported values.",
                ))
                .child(import_row),
        )
        .child(choice(
            s,
            "terminal_cursor_style",
            "Cursor style",
            "Auto uses your Ghostty config or program DECSCUSR escapes.",
            &[
                ("auto", "Auto"),
                ("block", "Block"),
                ("bar", "Bar"),
                ("underline", "Underline"),
            ],
        ))
        .child(
            group(t)
                .child(section(
                    t,
                    "Terminal font size",
                    "Auto uses Ghostty's font-size or Saturn's code font size.",
                ))
                .child(sizes),
        )
        .child(
            group(t)
                .child(section(
                    t,
                    "External terminal",
                    "Open the current checkout in your own terminal emulator (Ctrl+Alt+X). Supports {cwd} and {session} placeholders. Leave empty to auto-detect.",
                ))
                .child(
                    row()
                        .w_full()
                        .gap(8.)
                        .center_y()
                        .child(ext_field)
                        .child(
                            pill(t, "settings-apply-terminal-external", "Apply", true).on_press(
                                |s: &mut State, tx: &mut Tx| {
                                    patch(
                                        s,
                                        "terminal_external",
                                        json!(s.settings.terminal_external.text.trim()),
                                        tx,
                                    )
                                },
                            ),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.)
                        .child(
                            pill(t, "settings-launch-external-terminal", "Open external terminal", false)
                                .on_press(|s: &mut State, _tx: &mut Tx| crate::terminal::open_external(s)),
                        ),
                ),
        )
        .child(
            group(t).child(section(
                t,
                "Shipped CLI tools",
                "Saturn bundles ripgrep (rg), fd, fzf, and bat on a fallback PATH suffix. Tools you install yourself always take precedence, and you can replace the terminal pane itself in ui.rn.",
            )),
        )
}

pub(super) fn snapshots(s: &State) -> El {
    let t = &s.theme;
    let number = |key: &'static str, title: &str, description: &str, default, values: &[(u64, &str)]| {
        let active = s.number_preference(key, default);
        let mut options = row().w_full().gap(6.).center_y();
        for &(value, name) in values {
            let item = pill(t, &format!("settings-{key}-{value}"), name, value == active)
                .on_press(move |s: &mut State, tx: &mut Tx| patch(s, key, json!(value), tx));
            options = options.child(item);
        }
        group(t).child(section(t, title, description)).child(options)
    };
    let mut colors = row().w_full().gap(9.).center_y();
    for color in crate::markup::COLORS {
        let value = format!("#{color:06x}");
        let selected = s.preference("snap_color") == value;
        colors = colors.child(
            el().key(format!("settings-snap-color-{color}"))
                .label(format!("Pen colour {value}")).role("button").focusable(true)
                .size(25., 25.).radius(13.).fill(c(color))
                .border(if selected { 2. } else { 0. }, c(t.text))
                .on_press(move |s: &mut State, tx: &mut Tx| patch(s, "snap_color", json!(value), tx)),
        );
    }
    col()
        .w_full()
        .gap(10.)
        .child(choice(
            s, "snap_after", "After taking a snapshot",
            "Choose the quick capture action and the highlighted review button. Chats are never sent automatically.",
            &[("attach", "Attach to draft"), ("keep", "Keep in Snapshots")],
        ))
        .child(number("snap_delay", "Wait before a screenshot",
            "Leave time to open a menu or move the pointer.", 0, &[(0, "No delay"), (3, "3 s"), (5, "5 s")]))
        .child(choice(s, "speech_language", "Speech language",
            "Applies to dictation and recorded narration on the chosen machine.",
            &[("auto", "Auto"), ("da", "Dansk"), ("en", "English")]))
        .child(number("snap_fps", "Recording frame rate",
            "Higher frame rates use more storage.", 30, &[(15, "15 fps"), (30, "30 fps"), (60, "60 fps")]))
        .child(number("snap_limit", "Automatically stop recording",
            "The local recorder also enforces this limit when the window is idle.", 5, &[(1, "1 min"), (5, "5 min"), (15, "15 min")]))
        .child(choice(
            s, "snap_pen", "Pen width", "Default width for marking up a screenshot.",
            &[("thin", "Thin"), ("medium", "Medium"), ("thick", "Thick")],
        ))
        .child(group(t).child(section(t, "Pen colour", "Masks always use solid black.")).child(colors))
}

fn filter(s:&State,placeholder:&'static str)->El{
    let t=&s.theme;
    let input=&s.settings.help_query;
    row().w_full().h(39.).center_y().px(11.).gap(9.).radius(10.).fill(c(t.side))
        .border(1.,c(if input.focused{t.ink}else{t.border}))
        .child(icon("search",16.,t.muted))
        .child(text_input(input,TextStyle::new(13.,400.)).key("command-filter")
            .label(placeholder).single_line().h(32.).grow(1.).min_w(0.).py(7.)
            .color(c(t.text)).placeholder(placeholder,c(t.dim)).on_edit(|s:&mut State|&mut s.settings.help_query))
}

pub(super) fn bindings(s:&State)->El{
    if let Some(form)=shortcuts::render(s){return form;}
    let t=&s.theme;
    let mut body=col().w_full().gap(10.).child(section(t,"Keyboard shortcuts","Find an action, check what owns its shortcut, or open the source. An empty binding in keys.toml disables the default."))
        .child(filter(s,"Search by action, key or source"))
        .child(link(t,"Edit ui.rn","pencil","settings:layout"))
        .child(link(t,"Open keys.toml in configured editor","keyboard","config.source:keys.toml"));
    if let Some(action)=shortcuts::button_for(s,"custom:new",""){
        body=body.child(row().child(action).child(spring()));
    }
    for problem in &s.commands.conflicts {
        body=body.child(label(problem,13.,500.,t.error).wrap());
    }
    let q=s.settings.help_query.text.trim().to_lowercase();
    let mut list=group(t);
    let mut count=0;
    for (category,title,id) in commands::catalog(s) {
        let mut sources=Vec::new();
        let mut hints=Vec::new();
        for b in s.commands.bindings.iter().filter(|b|b.action==id) {
            hints.push(b.hint.clone());
            sources.push(if b.scope=="workspace"{b.source.clone()}else{format!("{} · {}",b.scope,b.source)});
        }
        for b in s.commands.sequences.iter().filter(|b|b.id==id){
            hints.push(b.keys.clone());
            sources.push(format!("{} · {}",b.scope,b.source));
        }
        if let Some(detail)=s.commands.explanations.get(&id){sources.push(detail.clone());}
        let origin=sources.join("  ·  ");
        let hints=if hints.is_empty(){"—".to_string()}else{hints.join(" / ")};
        if !q.is_empty() && !format!("{category} {title} {id} {origin} {hints}").to_lowercase().contains(&q){continue;}
        count+=1;
        let mut entry=col().w_full().gap(5.).py(3.)
            .child(row().w_full().center_y().gap(8.)
                .child(label(&title,13.,520.,t.text).min_w(0.).grow(1.).truncate())
                .child(mono(&hints,12.,t.accent).px(8.).py(4.).radius(6.).fill(c(t.bubble))))
            .child(mono(&id,11.5,t.muted).truncate());
        if !origin.is_empty(){entry=entry.child(label(&origin,12.,400.,t.dim).wrap());}
        let mut line=row().w_full().center_y().gap(10.).child(entry.w(0.).min_w(0.).grow(1.));
        if let Some(edit)=shortcuts::button_for(s,&id,&title){line=line.child(edit);}
        list=list.child(line).child(el().w_full().h(1.).fill(c(t.divider)));
    }
    if count==0 {list=list.child(label("No matching shortcuts",13.,400.,t.dim));}
    body.child(list)
}

pub(super) fn rune(s:&State)->El{
    let t=&s.theme;
    let status=&s.commands.status;
    let info=if status.enabled {format!("Revision {}  ·  {} commands  ·  {} modules",status.revision,status.commands.len(),status.modules.len())}
        else{"Personal automation is off on this daemon.".into()};
    let mut header=group(t).child(section(t,"Personal configuration",&info))
        .child(link(t,"Edit Rune config","pencil","config.edit"));
    if s.commands.enhanced {header=header.child(link(t,"Check configuration without activating it","search","config.check"));}
    if status.enabled {header=header.child(link(t,"Reload Rune config","refresh","config.reload"));}
    if let Some(error)=&status.error{header=header.child(mono(error,12.,t.error).wrap());}
    if let Some(checked)=&s.commands.checking {header=header.child(label(checked,13.,400.,t.muted).wrap());}
    for path in &status.modules {header=header.child(link(t,path,"pencil",&format!("config.source:{path}")));}
    let mut body=col().w_full().gap(12.).child(header).child(link(t,"Inspect shortcut","keyboard","config.inspect"));
    if !status.messages.is_empty() || status.dropped_events>0 {
        let mut log=group(t).child(section(t,"Rune messages",&format!("Most recent first  ·  {} events dropped",status.dropped_events)));
        for msg in status.messages.iter().rev(){log=log.child(label(msg,13.,400.,t.text).wrap());}
        body=body.child(log);
    }
    let mut reference=group(t).child(section(t,"API v1","Options are local presentation settings. Your permissions and the daemon’s trust settings are managed separately."))
        .child(filter(s,"Search options, events or permissions"));
    let q=s.settings.help_query.text.trim().to_lowercase();
    let schema=saturn_rune::options::schema();
    for spec in schema.as_array().unwrap(){
        let name=spec["name"].as_str().unwrap();
        if !name.contains(&q){continue;}
        reference=reference.child(mono(name,13.,t.accent)).child(label(&format!("Default {}   ·   Allowed {}",spec["default"],spec["allowed"]),12.,400.,t.muted).wrap());
        for v in status.options.iter().filter(|v|v.name==name){
            reference=reference.child(label(&format!("{}  ·  {}  ·  {}",v.value,v.scope,v.source),12.,500.,t.text).wrap());
        }
    }
    if "test.finished".contains(&q) {
        reference=reference.child(section(t,"test.finished","The event includes id, session_id, name and status. A handler can return a message once a test has finished."))
            .child(mono("saturn::on(\"test.finished\", report_failure);",12.,t.accent).wrap());
    }
    let permissions=saturn_rune::package::PERMISSIONS.iter().filter(|id|id.contains(&q)).copied().collect::<Vec<_>>();
    if !permissions.is_empty(){reference=reference.child(section(t,"Permissions",&permissions.join("  ·  ")));}
    body.child(reference)
}

mod components;
pub(super) use components::render as components;
