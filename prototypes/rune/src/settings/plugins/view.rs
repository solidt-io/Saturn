use super::*;
use tiles::Rail;

fn toolbar(s: &State, compact: bool) -> El {
    let t = &s.theme;
    let p = &s.settings.plugins;
    let mut field = row()
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .center_y()
        .gap(9.)
        .px(12.)
        .h(37.)
        .radius(9.)
        .border(1., c(if p.query.focused { t.ink } else { t.border }))
        .fill(c(t.side).alpha(0.7))
        .child(icon("search", 15., t.dim))
        .child(
            text_input(&p.query, TextStyle::new(13., 400.))
                .key("plugin-filter")
                .label("Filter installed plugins and themes")
                .single_line()
                .h(32.)
                .py(7.)
                .grow(1.)
                .min_w(0.)
                .color(c(t.text))
                .placeholder(
                    if compact {
                        "Filter…"
                    } else {
                        "Filter plugins and themes…"
                    },
                    c(t.dim),
                )
                .on_edit(|s: &mut State| &mut s.settings.plugins.query),
        );
    if !p.query.text.is_empty() {
        field = field.child(
            row()
                .key("plugin-clear")
                .role("button")
                .label("Clear filter")
                .focusable(true)
                .size(22., 22.)
                .center()
                .radius(5.)
                .hover(c(t.hover))
                .child(icon("x", 14., t.muted))
                .on_press(|s: &mut State| s.settings.plugins.query = TextEdit::default()),
        );
    }
    let mut refresh_button = row()
        .key("plugin-refresh")
        .role("button")
        .label("Refresh plugin list")
        .focusable(true)
        .h(37.)
        .px(13.)
        .gap(7.)
        .center()
        .radius(9.)
        .fill(c(t.button))
        .border(1., c(t.border))
        .hover(c(t.hover))
        .child(icon("refresh", 15., t.muted))
        .on_press(|s: &mut State, tx: &mut Tx| {
            refresh(s);
            tx.request_poll();
        });
    if !compact {
        refresh_button = refresh_button.child(label(
            if p.loading { "Loading…" } else { "Refresh" },
            13.,
            500.,
            t.text,
        ));
    }
    if p.loading {
        refresh_button = refresh_button.opacity(0.6).inert();
    }
    row()
        .w_full()
        .gap(10.)
        .center_y()
        .child(field)
        .child(refresh_button)
}

fn heading(t: &Appearance, title: &str, detail: &str) -> El {
    row()
        .w_full()
        .center_y()
        .gap(9.)
        .pt(8.)
        .child(label(title, 16., 600., t.text))
        .child(label(detail, 12., 400., t.dim).shrink().truncate())
}

fn theme_card(s: &State, entry: Option<&PluginInfo>, selected: Option<&str>) -> El {
    let t = &s.theme;
    let p = &s.settings.plugins;
    let active = entry.map(|e| e.id.as_str()) == selected;
    let name = entry.map_or("Saturn", |e| e.name.as_str());
    let key = entry.map_or_else(
        || "theme-default".to_owned(),
        |e| format!("plugin-theme-{}", e.id),
    );
    let palette = match entry {
        Some(e) => p.palettes.get(&e.id),
        None => Some(&p.base),
    };
    let detail = entry.map_or_else(
        || "From ui.rn".to_owned(),
        |e| {
            let mut text = if e.builtin { "Built in" } else { "Local" }.to_owned();
            if !e.version.is_empty() {
                text.push_str(&format!("  ·  {}", e.version));
            }
            if e.js {
                text.push_str("  ·  JS");
            }
            text
        },
    );
    let mut card = tiles::card(t, &key, name, active)
        .child(tiles::preview(t, palette, Rail::Left))
        .child(
            col()
                .w_full()
                .gap(3.)
                .child(tiles::caption(t, name, active))
                .child(label(detail, 12., 400., t.muted).px(3.).truncate()),
        );
    if let Some(message) = entry.and_then(|e| e.error.as_ref()) {
        card = card.child(label(message, 12., 400., t.error).wrap_anywhere());
    }
    if active || p.loading || entry.is_some_and(|e| e.error.is_some()) {
        return card.inert();
    }
    if let Some(plugin) = entry {
        let target = plugin.id.clone();
        card.on_press(move |s: &mut State, tx: &mut Tx| toggle(s, &target, false, tx))
    } else {
        card.on_press(|s: &mut State, tx: &mut Tx| {
            if let Some(id) = s
                .settings
                .plugins
                .installed
                .as_ref()
                .and_then(|state| state.theme.clone())
            {
                request(
                    s,
                    "plugins.set",
                    json!({"id":id,"active":false,"kind":"theme"}),
                );
                tx.request_poll();
            }
        })
    }
}

fn confirm(t: &Appearance, plugin: &PluginInfo) -> El {
    let id = plugin.id.clone();
    col().key("plugin-trust").w_full().gap(9.).padding(13.).radius(9.)
        .fill(c(t.waiting).alpha(0.08)).border(1., c(t.waiting).alpha(0.28))
        .child(label(format!("Trust {} in Saturn Classic?", plugin.name),14.,600.,t.text).wrap())
        .child(label("Its JavaScript can read sessions and send commands to saturnd in the classic desktop. Enable it only if you trust its source.",13.,400.,t.muted).wrap())
        .child(row().w_full().gap(8.)
            .child(controls::pill(t, "plugin-cancel", "Cancel", false)
                .on_press(|s: &mut State|s.settings.plugins.confirm = None))
            .child(controls::pill(t, "plugin-allow", "Trust and enable", true)
                .on_press(move |s: &mut State, tx: &mut Tx| toggle(s, &id, true, tx))))
}

struct Entry<'a> {
    name: &'a str,
    description: &'a str,
    meta: String,
    error: Option<&'a str>,
    icon: &'a str,
    active: bool,
}

impl Entry<'_> {
    fn switch(&self, t: &Appearance, key: String, target: &str) -> El {
        let mut switch = row()
            .key(key)
            .focusable(true)
            .role("switch")
            .label(format!(
                "{} {} in {target}",
                if self.active { "Disable" } else { "Enable" },
                self.name
            ))
            .size(34., 20.)
            .center_y()
            .px(3.)
            .radius(10.)
            .fill(c(if self.active { t.ink } else { t.border }));
        if self.active {
            switch = switch.child(spring());
        }
        switch.child(el().size(14., 14.).radius(7.).fill(c(0xffffff)))
    }

    fn card(
        &self,
        t: &Appearance,
        key: String,
        compact: bool,
        switch: El,
        source: Option<El>,
    ) -> El {
        let mut content = col()
            .w(0.)
            .min_w(0.)
            .grow(1.)
            .gap(4.)
            .child(label(self.name, 14., 600., t.text).truncate())
            .child(label(&self.meta, 12., 400., t.dim).wrap_anywhere());
        if !self.description.is_empty() {
            content = content.child(label(self.description, 13., 400., t.muted).wrap_anywhere());
        }
        if let Some(error) = self.error {
            content = content.child(label(error, 12., 400., t.error).wrap_anywhere());
        }
        let mut line = row().w_full().center_y().gap(12.);
        if !compact {
            let (glyph, tint) = if self.error.is_some() {
                ("warn", t.waiting)
            } else {
                (
                    self.icon,
                    match self.icon {
                        "canvas" => t.working,
                        "cube" => t.muted,
                        _ => t.accent,
                    },
                )
            };
            line = line.child(
                el().size(37., 37.)
                    .radius(10.)
                    .center()
                    .fill(c(tint).alpha(0.12))
                    .child(icon(glyph, 19., tint)),
            );
        }
        line = line.child(content);
        if let Some(source) = source {
            line = line.child(source);
        }
        if !compact {
            line = line.child(label(
                if self.active { "On" } else { "Off" },
                12.,
                500.,
                if self.active { t.accent } else { t.dim },
            ));
        }
        controls::group(t).key(key).child(line.child(switch))
    }
}

fn extension(s: &State, plugin: &PluginInfo, compact: bool) -> El {
    let t = &s.theme;
    let p = &s.settings.plugins;
    let mut meta = vec![plugin.id.as_str()];
    if !plugin.version.is_empty() {
        meta.push(&plugin.version);
    }
    meta.push(if plugin.builtin { "Built in" } else { "Local" });
    if plugin.js {
        meta.push("JS");
    }
    if plugin.css {
        meta.push("CSS");
    }
    let item = Entry {
        name: &plugin.name,
        description: &plugin.description,
        meta: meta.join("  ·  "),
        error: plugin.error.as_deref(),
        icon: if plugin.js { "cube" } else { "canvas" },
        active: plugin.active,
    };
    let id = plugin.id.clone();
    let mut switch = item
        .switch(t, format!("plugin-toggle-{id}"), "the classic desktop")
        .on_press(move |s: &mut State, tx: &mut Tx| toggle(s, &id, false, tx));
    if s.sample || p.loading || (!plugin.active && plugin.error.is_some()) {
        switch = switch.inert().opacity(0.6);
    }
    let mut card = item.card(t, format!("plugin-{}", plugin.id), compact, switch, None);
    if p.confirm.as_deref() == Some(&plugin.id) {
        card = card.child(confirm(t, plugin));
    }
    if let Some(hints)=p.migration.get(&plugin.id) {
        let mut help=col().w_full().gap(5.).pt(5.)
            .key(format!("plugin-migration-{}",plugin.id))
            .child(label("Moving this plugin to Rune",13.,550.,t.text))
            .child(label("Possible replacements based on the active classic source.",12.,430.,t.muted).wrap());
        for hint in hints {
            help=help.child(row().w_full().gap(8.)
                .child(mono(format!(".{}",hint.api),12.,t.accent).w(86.))
                .child(label(hint.target,12.,430.,t.muted).min_w(0.).grow(1.).wrap()));
        }
        card=card.child(help);
    }
    card
}

fn folder(t: &Appearance, key: &str, path: String) -> El {
    let short = std::path::Path::new(&path)
        .strip_prefix(paths::home())
        .map_or_else(
            |_| path.clone(),
            |relative| format!("~/{}", relative.display()),
        );
    row()
        .key(format!("{key}-folder"))
        .w_full()
        .gap(8.)
        .px(5.)
        .center_y()
        .child(icon("folder", 15., t.dim))
        .child(mono(short, 12., t.muted).grow(1.).min_w(0.).wrap_anywhere())
        .child(
            row()
                .key(format!("{key}-copy"))
                .role("button")
                .focusable(true)
                .label("Copy plugins path")
                .center()
                .size(28., 28.)
                .radius(7.)
                .hover(c(t.hover))
                .child(icon("copy", 15., t.muted))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    tx.copy(&path);
                    s.notice = Some("Plugin folder path copied".into());
                }),
        )
}

mod native;

pub(crate) fn render(s: &State, width: f32) -> El {
    let t = &s.theme;
    let p = &s.settings.plugins;
    let compact = width < 470.;
    let mut body = col().w_full().gap(13.).child(toolbar(s, compact));
    if let Some(error) = &p.error {
        body = body.child(label(error, 13., 400., t.error).wrap());
    }
    let query = p.query.text.trim().to_lowercase();
    let native = native::list(s, &query, compact);
    let has_native = native.is_some();
    if let Some(entries) = native {
        body = body.child(entries);
    }
    let Some(state) = &p.installed else {
        return if p.loading {
            body.child(label("Loading installed plugins…", 13., 400., t.muted))
        } else {
            body
        };
    };
    let matching = |plugin: &&PluginInfo| {
        query.is_empty()
            || [&plugin.name, &plugin.id, &plugin.description]
                .iter()
                .any(|field| field.to_lowercase().contains(&query))
    };
    let mut cards = Vec::new();
    if "saturn".contains(&query) {
        cards.push(theme_card(s, None, state.theme.as_deref()));
    }
    for plugin in state
        .plugins
        .iter()
        .filter(|e| e.kind == PluginKind::Theme)
        .filter(matching)
    {
        cards.push(theme_card(s, Some(plugin), state.theme.as_deref()));
    }
    let themes = !cards.is_empty();
    if themes {
        let columns = if width >= 720. && (cards.len() == 4 || cards.len() >= 7) {
            4
        } else if width >= 535. {
            3
        } else if width >= 320. {
            2
        } else {
            1
        };
        body = body
            .child(heading(
                t,
                "Themes",
                if s.sample {
                    "Preview in this window"
                } else {
                    "Shared with the classic desktop"
                },
            ))
            .child(tiles::grid(cards, columns));
        if let Some(id) = &state.theme
            && !p.palettes.contains_key(id)
        {
            body = body.child(
                label(
                    format!("No supported colors for “{id}”. Using your layout colors."),
                    13.,
                    400.,
                    t.waiting,
                )
                .wrap(),
            );
        }
        if let Some(entry) = p.confirm.as_deref().and_then(|id| p.item(id))
            && entry.kind == PluginKind::Theme
        {
            body = body.child(confirm(t, entry));
        }
    }
    let extensions: Vec<_> = state
        .plugins
        .iter()
        .filter(|e| e.kind == PluginKind::Plugin)
        .filter(matching)
        .collect();
    if !extensions.is_empty() {
        body = body.child(heading(t, "Classic extensions", &format!("{} {}", extensions.len(), if query.is_empty() {"installed"} else {"matching"})))
            .child(label(if s.sample {
                "These run in the classic desktop. Open Saturn with --live to change their settings."
            } else {
                "These switches control the classic desktop. Rune UI does not run JavaScript or apply CSS selectors."
            },13.,400.,t.muted).wrap());
        for entry in extensions {
            body = body.child(extension(s, entry, compact));
        }
    } else if query.is_empty() {
        body = body.child(heading(t, "Classic extensions", ""))
            .child(controls::group(t).key("plugin-empty").child(
                row().w_full().gap(13.).center_y()
                    .child(el().size(40.,40.).radius(11.).center().fill(c(t.panel))
                        .child(icon("cube",20.,t.muted)))
                    .child(col().w(0.).grow(1.).gap(4.)
                        .child(label("No classic extensions installed",14.,600.,t.text))
                        .child(label("JavaScript and CSS plugins for the classic desktop appear here.",13.,400.,t.muted).wrap()))));
    } else if !themes && !has_native {
        body = body.child(controls::group(t).key("plugin-no-results").child(label(
            "No matching plugins or themes",
            14.,
            500.,
            t.text,
        )));
    }
    if !s.sample && query.is_empty() {
        body=body.child(classic_controls(s));
    }
    if query.is_empty()
        || state
            .plugins
            .iter()
            .any(|e| e.kind == PluginKind::Plugin && matching(&e))
    {
        body = body.child(folder(t, "plugin", state.dir.clone()));
    }
    body.child(el().w_full().h(1.).fill(c(t.divider))).child(
        button("plugin-layout", "Edit Rune layout", "settings:layout")
            .w_full()
            .h(68.)
            .radius(11.)
            .gap(12.)
            .px(14.)
            .border(1., c(t.ink).alpha(0.3))
            .linear_gradient(0., [(0., c(t.ink).alpha(0.13)), (1., c(t.elevated))])
            .child(icon("overview", 20., t.accent))
            .child(
                col()
                    .w(0.)
                    .grow(1.)
                    .gap(3.)
                    .child(label("Layout editor", 14., 600., t.text))
                    .child(label("Choose a preset or edit ui.rn", 13., 400., t.muted).truncate()),
            )
            .child(icon("chev-r", 15., t.muted)),
    )
}

fn classic_controls(s:&State)->El{
    let t=&s.theme;
    let p=&s.settings.plugins;
    let id=p.new_id.text.trim();
    let valid=saturn_tools::plugins::valid_id(id);
    let exists=p.item(id).is_some();
    let mut group=controls::group(t).key("classic-tools")
        .child(label("Themes and classic extensions",14.,600.,t.text))
        .child(label("Create a CSS theme or a starter for the classic desktop. For Rune plugins, choose Local code.",13.,430.,t.muted).wrap())
        .child(text_input(&p.new_id,TextStyle::new(13.,420.))
            .key("classic-id").label("New classic plugin ID").single_line()
            .h(34.).w_full().radius(8.).px(10.).py(7.).fill(c(t.code))
            .placeholder("my-theme",c(t.dim)).color(c(t.text))
            .on_edit(|s:&mut State|&mut s.settings.plugins.new_id));
    if exists || (!id.is_empty() && !valid){
        group=group.child(label(if exists{"This ID is already in use."}else{"Use lowercase letters, digits, underscores or hyphens."},12.,450.,t.waiting).wrap());
    }
    let mut actions=row().w_full().flex_wrap().center_y().gap(8.);
    for (key,name,kind) in [("theme","Create theme",PluginKind::Theme),("js","Create classic plugin",PluginKind::Plugin)]{
        let control=controls::pill(t,&format!("classic-create-{key}"),name,false);
        actions=actions.child(if valid && !exists{
            control.on_press(move|s:&mut State,tx:&mut Tx|{
                let id=s.settings.plugins.new_id.text.trim();
                if s.sample || !saturn_tools::plugins::valid_id(id) || s.settings.plugins.item(id).is_some(){return;}
                let params=json!({"id":id,"kind":kind});
                request(s,"plugins.create",params);
                tx.request_poll();
            })
        }else{control.inert().opacity(0.55)});
    }
    group=group.child(actions.child(controls::pill(t,"classic-reload","Reload classic plugins",false)
        .on_press(|s:&mut State,tx:&mut Tx|{s.settings.plugins.reload_review=true;tx.scroll_into_view("classic-confirm");})));
    if p.reload_review {
        group=group.child(label("Open classic windows may run enabled JavaScript again. Only reload code you trust.",13.,460.,t.waiting).wrap())
            .child(row().w_full().gap(8.).child(controls::pill(t,"classic-cancel","Cancel",false)
                .on_press(|s:&mut State|s.settings.plugins.reload_review=false))
                .child(controls::pill(t,"classic-confirm","Reload plugins",true)
                    .on_press(|s:&mut State,tx:&mut Tx|{
                        if !s.sample && s.settings.plugins.reload_review {
                            request(s,"plugins.reload",json!({}));tx.request_poll();
                        }
                    })));
    }
    if p.loading{group.inert()}else{group}
}
