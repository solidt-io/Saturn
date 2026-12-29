//! Settings shared with Saturn's existing [app] table and per-window Rune
//! state. Remote sessions never override local preferences or key bindings.
use super::*;

use rune_ui::{ScrollSpec, TextEdit, TextStyle, col, el, row, text_input};
use saturn_base::protocol::{AgentDef, Worktrees};
use style::{button, c, icon, label, mono, spring, surface};

#[derive(Default)]
pub struct Settings {
    pub(crate) profiles:profiles::Profiles,
    pub(crate) tab: String,
    script: scripts::Draft,
    plugins: plugins::Catalog,
    packages: packages::Manager,
    sdk: TextEdit,
    terminal_external: TextEdit,
    help_query: TextEdit,
    shortcut:Option<shortcuts::Edit>,
    worktrees: worktrees::Manager,
    agent_defs: Vec<AgentDef>,
    provider_filter:TextEdit,
    provider_check:Option<providers::Report>,
    error: Option<String>,
    loading: bool,
    request: u64,
    values: Value,
    preferences: preferences::Preferences,
    generation: u64,
    pub path: Option<PathBuf>,
    personal: Option<PathBuf>,
    pub layout_wake: Option<Waker>,
    pub script_width: f32,
}

impl Settings {
    pub fn new(path: Option<PathBuf>, personal: Option<PathBuf>, theme: &Appearance) -> Self {
        Self {
            path,
            personal,
            script_width: theme.message_width,
            plugins: plugins::Catalog::new(theme),
            ..Self::default()
        }
    }
}

impl State {
    pub(crate) fn number_preference(&self, key: &str, default: u64) -> u64 {
        self.settings.values[key].as_u64().unwrap_or(default)
    }

    pub fn preference(&self, key: &str) -> &str {
        self.settings.values[key].as_str().or_else(||preferences::defaults()[key].as_str()).unwrap_or_default()
    }

    pub(crate) fn flag(&self,key:&str)->bool{
        self.settings.values[key].as_bool().or_else(||preferences::defaults()[key].as_bool()).unwrap_or(false)
    }

    pub fn apply_width(&mut self) {
        self.theme.message_width = match self.preference("chat_width") {
            "narrow" => 600.,
            "wide" => 1152.,
            "full" => 4096.,
            _ => self.settings.script_width,
        };
        commands::apply_options(self);
    }
}

pub fn load(s: &mut State) {
    if !s.sample {
        plugins::refresh(s);
    }
    let generation = s.settings.generation;
    s.request("", "app.get", json!({}), move |s, r, _| {
        if generation == s.settings.generation
            && let Ok(v) = r
        {
            apply(s, &v);
        }
    });
}

mod controls;
mod preferences;
pub(crate) use preferences::{apply,hello,host,patch,sparse,tick};
mod providers;
pub(crate) mod shortcuts;
pub(crate) mod plugins;
pub(crate) mod packages;
pub(crate) mod scripts;
pub(crate) mod profiles;
mod theme;
mod tiles;
pub(crate) mod worktrees;

pub fn reapply(s:&mut State){plugins::retheme(s);}

pub fn install_appearance(s: &mut State, theme: Appearance) {
    s.settings.script_width = theme.message_width;
    s.settings.plugins.base = theme;
    plugins::retheme(s);
}

const TABS: &[(&str, &str, &str)] = &[
    ("general", "General", "gear"),
    ("thread", "Thread", "chat"),
    ("wiki", "LLM Wiki", "wiki"),
    ("providers", "Providers", "sparkle"),
    ("environments", "Environments", "laptop"),
    ("worktrees", "Worktrees", "branch"),
    ("phone", "Phone", "phone"),
    ("terminal", "Terminal", "terminal"),
    ("browser", "Browser", "globe"),
    ("device", "Emulator", "device"),
    ("snapshots", "Snapshots", "camera"),
    ("plugins", "Plugins", "cube"),
    ("layout", "Layout", "overview"),
    ("keyboard", "Keyboard", "keyboard"),
    ("rune", "Rune", "terminal"),
    ("components","Components","overview"),
];

fn fetch_providers(s: &mut State, tx: &mut Tx,refresh:bool) {
    s.settings.request=s.settings.request.wrapping_add(1);
    let id = s.settings.request;
    s.settings.loading = true;
    s.settings.error = None;
    s.request("", "agents.list", if refresh{json!({"refresh":true})}else{json!({})}, move |s, r, _| {
        if id != s.settings.request {
            return;
        }
        s.settings.loading = false;
        let result = r.and_then(|data| {
            serde_json::from_value(data).map(|v| s.settings.agent_defs = v)
            .map_err(|e| e.to_string())
        });
        if let Err(e) = result {
            s.settings.error = Some(e);
        }
    });
    tx.request_poll();
}

pub fn open(s: &mut State, tab: &str, tx: &mut Tx) {
    s.page = "settings".into();
    preferences::enter(s);
    let ui = &mut s.settings;
    if TABS.iter().any(|(id, _, _)| tab == *id) {
        ui.tab = tab.to_owned();
    }
    if ui.tab.is_empty() {
        ui.tab = "general".into();
    }
    ui.error = None;
    if let Some(edit)=ui.shortcut.as_mut(){edit.release_capture();}
    ui.request = ui.request.wrapping_add(1);
    ui.loading = false;
    match ui.tab.as_str() {
        "plugins" => {
            plugins::open(s);
            commands::refresh(s, false);
            tx.request_poll();
        }
        "components"|"keyboard"|"rune"=>{
            s.settings.help_query.clear();
            commands::refresh(s,false);
            tx.request_poll();
        }
        "layout" => scripts::load(s, false),
        "environments" => pages::load_spaces(s, tx),
        "wiki" => pages::load_wiki(s, tx),
        "providers"|"thread" => fetch_providers(s, tx,false),
        "worktrees" => worktrees::open(s, String::new(), tx),
        "browser" => browser::setup(s),
        "terminal" => {
            s.settings.terminal_external = TextEdit::new(
                s.preference("terminal_external").to_owned(),
            );
        }
        "device" => s.settings.sdk = TextEdit::new(s.preference("device_sdk").to_owned()),
        _ => {}
    }
    tx.scroll_to("settings-content", 0., 0.);
}

pub fn render(s: &State, cx: &Cx<State>) -> El {
    let t = &s.theme;
    let ui = &s.settings;
    let (w, h) = cx.window_size();
    let (width, height) = cx
        .window_layout("workspace-page")
        .map_or(((w - 270.).max(360.), h), |r| (r[2], r[3]));
    let narrow = width < 780.;
    let rail = if narrow { 58. } else { 192. };
    let content_width = (width - rail).min(864.) - if narrow { 28. } else { 60. };
    let mut nav = col()
        .key("settings-nav")
        .role("navigation")
        .label("Settings")
        .w(rail)
        .h_full()
        .gap(4.)
        .scroll(ScrollSpec::default())
        .fill(c(t.side).alpha(0.7))
        .padding(10.)
        .pt(22.)
        .border_sides([0., 1., 0., 0.], c(t.divider));
    let mut current = ("Settings", "gear");
    for &(id, name, glyph) in TABS {
        let group = match id {
            "general" => Some("WORKSPACE"),
            "providers" => Some("DEVELOPMENT"),
            "plugins" => Some("PERSONALIZATION"),
            _ => None,
        };
        if let Some(title) = group {
            if !narrow {
                nav = nav.child(
                    row()
                        .w_full()
                        .px(10.)
                        .pt(if id == "general" { 2. } else { 20. })
                        .pb(4.)
                        .child(label(title, 10.5, 600., t.dim)),
                );
            } else if id != "general" {
                nav = nav.child(el().w_full().h(1.).fill(c(t.divider)));
            }
        }
        let selected = id == ui.tab;
        let mut item = button(format!("settings-{id}"), name, format!("settings:{id}"))
            .w_full()
            .h(35.)
            .radius(9.)
            .hover(c(t.hover))
            .px(10.)
            .gap(9.)
            .child(icon(glyph, 15., if selected { t.accent } else { t.muted }));
        if selected {
            current = (name, glyph);
            item = item.fill(c(t.selected));
        }
        if !narrow {
            item = item
                .child(label(
                    name,
                    13.,
                    500.,
                    if selected { t.text } else { t.muted },
                ))
                .child(spring());
        }
        nav = nav.child(item);
    }
    let head = row()
        .w_full()
        .center_y()
        .gap(11.)
        .child(
            el().size(33., 33.)
                .radius(9.)
                .center()
                .fill(c(t.bubble))
                .child(icon(current.1, 17., t.accent)),
        )
        .child(label(current.0, 22., 600., t.text))
        .child(spring())
        .child(
            button("settings-close", "Close settings", "chat")
                .size(30., 30.)
                .child(icon("x", 17., t.muted)),
        );
    let mut main = col()
        .w_full()
        .max_w(864.)
        .px(if narrow { 14. } else { 30. })
        .gap(14.)
        .child(head);
    if let Some(error) = &ui.error {
        main = main.child(label(error, 13., 400., t.error).wrap());
    }
    if ui.loading {
        main = main.child(label("Loading…", 13., 400., t.muted));
    }
    let body = match ui.tab.as_str() {
        "thread" => controls::thread(s),
        "terminal" => controls::terminal(s),
        "browser" => browser::settings(s),
        "device" => controls::device(s),
        "snapshots" => controls::snapshots(s),
        "plugins" => plugins::render(s, content_width, height),
        "layout" => scripts::render(s, height, content_width),
        "keyboard" => controls::bindings(s),
        "rune"=>controls::rune(s),
        "components"=>controls::components(s),
        "providers" => providers::render(s),
        "worktrees" => worktrees::render(s),
        "phone" => controls::group(t)
            .child(controls::section(t,"Connect a phone","Pair with this computer using a QR code. Treat the link as a private login."))
            .child(controls::link(t,"Pair phone","phone","pair"))
            .child(controls::link(t,"Connected machines","laptop","machines")),
        "environments" => controls::group(t)
            .child(controls::section(
                t,
                "Connected machines",
                "View online environments and their running terminals.",
            ))
            .child(controls::link(t, "Machines", "laptop", "machines"))
            .child(controls::link(t, "Pair phone", "phone", "pair"))
            .child(controls::link(t, "Sync settings", "sync", "sync"))
            .child(controls::link(t, "Hub history", "clock", "hub.history"))
            .child(controls::link(
                t,
                "Running terminals",
                "terminal",
                "terminals",
            ))
            .child(pages::space_settings(s)),
        "wiki" => pages::wiki_settings(s),
        _ => controls::general(s),
    };
    let area = surface(t)
        .key("settings-content")
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .h_full()
        .items_center()
        .py(26.)
        .scroll(ScrollSpec::default())
        .child(main.child(body));
    row()
        .key("settings-page")
        .w_full()
        .h_full()
        .child(nav)
        .child(area)
}
