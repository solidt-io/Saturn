#![forbid(unsafe_code)]
mod appearance;
mod browser;
mod client;
mod commands;
mod design;
mod desktop;
mod device;
mod environments;
mod extensions;
mod icons;
mod inspector;
mod layout;
mod markup;
mod media;
mod pages;
mod sample;
mod session;
mod settings;
mod style;
mod terminal;
mod usage;
mod view;

mod chat;
mod editor;
mod sidebar;

use appearance::Appearance;
use client::{Client, Reply, Response};
use layout::{Scene, Watcher};
use rune_ui::{AppSpec, Cx, El, Key, KeyEvent, Tx, Waker};
use saturn_base::{
    config::load_config,
    paths,
    protocol::{Project, Session},
};
use saturn_rune::{
    ProjectFile,
    ui::{Control, Node},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
};

#[derive(Default,Clone)]
struct Options {
    live: bool,
    path: Option<PathBuf>,
    bundled: bool,
    window:Option<String>,
    profile:Option<String>,
}

impl Options {
    fn parse<'a>(args: impl IntoIterator<Item = &'a str>) -> anyhow::Result<Self> {
        let mut args = args.into_iter();
        let mut options = Self::default();
        let mut mode = None;
        while let Some(arg) = args.next() {
            match arg {
                "--sample" | "--live" if mode.is_none() => mode = Some(arg == "--live"),
                "--window-id" if options.window.is_none()=>{
                    let name=args.next().filter(|v|saturn_rune::package::id(v))
                        .ok_or_else(||anyhow::anyhow!("--window-id needs a lowercase window name"))?;
                    options.window=Some(name.to_owned());
                }
                "--profile" if options.profile.is_none() && options.path.is_none() && !options.bundled=>{
                    let name=args.next().filter(|v|saturn_rune::package::id(v) && *v!="startup")
                        .ok_or_else(||anyhow::anyhow!("--profile needs standard, minimal or a local profile name"))?;
                    options.profile=Some(name.into());
                }
                "--ui" if options.profile.is_none() && options.path.is_none() && !options.bundled => {
                    let Some(path) = args
                        .next()
                        .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    else {
                        anyhow::bail!("--ui needs a file name");
                    };
                    options.path = Some(path.into());
                }
                "--bundled" if options.profile.is_none() && options.path.is_none() && !options.bundled => options.bundled = true,
                _ => anyhow::bail!(
                    "usage: saturn-rune-demo [--sample | --live] [--ui FILE | --profile NAME | --bundled] [--window-id NAME]"
                ),
            }
        }
        options.live = mode.unwrap_or(false);
        Ok(options)
    }

    fn file(&self) -> Option<PathBuf> {
        if self.bundled {
            return None;
        }
        if let Some(name)=&self.profile{
            return (!matches!(name.as_str(),"standard"|"minimal")).then(||paths::paths().config.join("profiles").join(name).join("ui.rn"));
        }
        if let Some(path) = &self.path {
            return Some(path.clone());
        }
        if let Some(dir) = std::env::var_os("SATURN_RUNE_DIR") {
            return Some(PathBuf::from(dir).join("ui.rn"));
        }
        if self.live {
            let config = paths::paths().config;
            return load_config(&config)
                .is_ok_and(|c| c.rune_enabled)
                .then(|| config.join("ui.rn"));
        }
        let local = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("ui.rn");
        local.exists().then_some(local)
    }
}

struct Machine {
    key: String,
    name: String,
    online: bool,
}

type Completion = Box<dyn FnOnce(&mut State, Reply, &mut Tx)>;

struct State {
    theme: Appearance,
    settings: settings::Settings,
    extensions: extensions::Host,
    desktop: desktop::Desktop,
    commands: commands::Registry,
    notice: Option<String>,
    root: Node,
    nav: Vec<Control>,
    tools: Vec<Control>,
    source: Option<(PathBuf, ProjectFile)>,
    watcher: Option<Watcher>,
    diagnostic: Option<String>,
    sample: bool,
    memory: Option<sample::Sample>,
    client: Option<Client>,
    pending: HashMap<u64, Completion>,
    replies: VecDeque<Response>,
    sequence: u64,
    machines: Vec<Machine>,
    owners: HashMap<String, String>,
    projects: Vec<Project>,
    sessions: Vec<Session>,
    waiting: HashSet<String>,
    active: Option<String>,
    sidebar: sidebar::Sidebar,
    chat: chat::Chat,
    editor: editor::Editor,
    inspector: inspector::Inspector,
    browser: browser::Browser,
    device: device::Device,
    media: media::Media,
    design: design::Design,
    environments: environments::Environments,
    usage: usage::Usage,
    pages: pages::Pages,
    terminal: terminal::Terminal,
    other_terminals:Vec<terminal::Terminal>,
    terminal_config: terminal::config::TerminalConfig,
    page: String,
    error: Option<String>,
    ui: view::Workspace,
}

impl State {
    fn new() -> Self {
        let options = Options::parse(rune_ui::extra_args().iter().map(String::as_str))
            .unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(2)
            });
        Self::from_options(options)
    }

    fn from_options(options: Options) -> Self {
        let sample = !options.live;
        let extensions = extensions::Host::new(options.live, options.bundled || options.profile.is_some());
        let selected = options.file();
        // An explicit file, recovery mode and the existing [rune] setting
        // take precedence. A desktop-only opt-in never enables init.rn.
        let personal = (options.live && options.profile.is_none() && !options.bundled && selected.is_none())
            .then(|| paths::paths().config.join("ui.rn"));
        let selected = selected.or_else(|| {
            personal
                .as_ref()
                .filter(|path| extensions.trusts_layout(path))
                .cloned()
        });
        let source = selected
            .as_ref()
            .map(|path| (path.clone(), ProjectFile::new(path.clone())));
        let Scene {
            components, fallbacks,
            root,
            theme,
            nav,
            tools,
            bindings,
        } = if options.profile.as_deref()==Some("minimal"){Scene::compile(layout::MINIMAL).unwrap_or_else(|_|Scene::bundled())}else{Scene::bundled()};
        let mut settings = settings::Settings::new(selected, personal, &theme);
        settings.profiles=settings::profiles::Profiles::from_options(&options);
        let mut s = Self {
            settings,
            extensions,
            desktop:desktop::Desktop::new(options.live,options.bundled).variant(options.profile.clone()),
            commands: commands::Registry::new(bindings),
            notice: None,
            root,
            theme,
            nav,
            tools,
            source,
            watcher: None,
            diagnostic: None,
            sample,
            memory: sample.then(sample::Sample::new),
            client: None,
            sequence: 0,
            pending: HashMap::new(),
            replies: VecDeque::new(),
            machines: Vec::new(),
            owners: HashMap::new(),
            projects: vec![],
            sessions: vec![],
            waiting: HashSet::new(),
            active: None,
            sidebar: sidebar::Sidebar::default(),
            chat: chat::Chat::default(),
            editor: editor::Editor::new(options.live, options.bundled),
            inspector: inspector::Inspector::default(),
            browser: browser::Browser::default(),
            device: device::Device::default(),
            media: media::Media::default(),
            design: design::Design::default(),
            environments: environments::Environments::default(),
            usage: usage::Usage::default(),
            pages: pages::Pages::default(),
            terminal: terminal::Terminal::default(),
            other_terminals:Vec::new(),
            terminal_config: if options.live {
                terminal::config::TerminalConfig::load_live(&paths::paths().config, None)
            } else {
                terminal::config::TerminalConfig::default()
            },
            page: String::new(),
            error: None,
            ui: view::Workspace::default(),
        };
        view::configure_window(&mut s,&options);
        s.ui.parts.declared=components;
        s.ui.parts.fallbacks=fallbacks;
        if let Some((path, file)) = &mut s.source
            && let Some(result) = file.poll(true, Scene::compile_with)
        {
            match result {
                Ok(Some(scene)) => s.install(scene),
                Err(e) => s.diagnostic = Some(format!("{} · {e:#}", path.display())),
                Ok(None) if options.path.is_some() || options.profile.is_some() => {
                    s.diagnostic = Some(format!("{} · File not found", path.display()))
                }
                Ok(None) => {}
            }
        }
        if sample {
            s.machines.push(Machine {
                key: String::new(),
                name: "thor".into(),
                online: true,
            });
            s.sync("");
        }
        s
    }

    fn install(&mut self, scene: Scene) {
        view::update_layout(self,&scene);
        settings::install_appearance(self, scene.theme);
        self.root = scene.root;
        self.ui.parts.declared=scene.components;
        self.ui.parts.fallbacks=scene.fallbacks;
        view::components::subscribe(self);
        self.nav = scene.nav;
        self.tools = scene.tools;
        self.commands.set_layout(scene.bindings);
        if saturn_rune::ui::view_surface(&self.page).is_some_and(|spec|spec.page()) && !pages::enabled(self)
        {
            self.page.clear();
        }
        self.ui.menu = None;
        self.diagnostic = None;
    }

    fn setup(&mut self, wake: Waker) {
        self.chat.setup(wake.clone());
        self.editor.setup(wake.clone());
        self.media.setup(wake.clone());
        self.desktop.setup(wake.clone());
        self.extensions.setup(wake.clone());
        self.settings.layout_wake = Some(wake.clone());
        if let Some((path, file)) = self.source.take() {
            match Watcher::new(path, file, wake.clone()) {
                Ok(w) => self.watcher = Some(w),
                Err(e) => self.diagnostic = Some(e.to_string()),
            }
        }
        if !self.sample && self.client.is_none() {
            match Client::start(wake) {
                Ok((client, machines)) => {
                    self.client = Some(client);
                    self.machines = machines;
                }
                Err(e) => self.error = Some(e.to_string()),
            }
        }
    }

    fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut dirty = false;
        if self.page != "design" {
            self.design.panel = false;
        }
        while let Some(result) = self.watcher.as_ref().and_then(Watcher::next_change) {
            settings::scripts::changed(self, result, tx);
            dirty = true;
        }
        dirty |= self.extensions.poll();
        dirty |= self.drain(tx);
        dirty |= desktop::poll(self,tx);
        dirty |= settings::profiles::poll(self,tx);
        if self.ui.inspector && view::components::disabled(self,"inspector"){
            self.ui.inspector=false;inspector::close(self,tx);dirty=true;
        }
        view::components::refresh(self,tx,false);
        dirty |= commands::tick(self, now, tx);
        dirty |= view::tick(self, now, tx);
        view::record(self);
        dirty |= editor::tick(self, now, tx);
        dirty |= pages::tick(self, now, tx);
        dirty |= inspector::tick(self, now, tx);
        dirty |= browser::tick(self, now, tx);
        dirty |= device::tick(self, now, tx);
        dirty |= media::tick(self, now, tx);
        if self.page=="design" && settings::packages::native(self,"design"){
            dirty |= design::tick(self, now, tx);
        }
        dirty |= usage::tick(self, now, tx);
        dirty
    }

    fn key(&mut self, key: &KeyEvent, tx: &mut Tx) -> bool {
        // Element previews require a focused descendant. This also covers
        // startup and explicit blur after leaving a terminal with F6.
        if tx.focused().is_none() && view::preview(self,key,tx) {
            return true;
        }
        if settings::scripts::preview_shortcut(self, key, tx) {
            return true;
        }
        if view::overlay_open(self) {
            return false;
        }
        if browser::key(self, key, tx) || pages::key(self, key, tx) {
            return true;
        }
        if let Some(action) = self.commands.binding(key, tx).map(str::to_owned) {
            if action=="chat.find" && (!self.page.is_empty() || !chat::conversation::available(self)) {
                return false;
            }
            self.dispatch(&action, tx);
            return true;
        }
        if chat::conversation::key(self,key,tx) {
            return true;
        }
        if key.key == Key::Escape {
            self.dispatch("dismiss", tx);
            return true;
        }
        false
    }
}

fn main() {
    media::run(AppSpec {
        min_size: Some((460., 360.)),
        fonts: style::FONTS,
        families: style::FAMILIES,
        setup: Some(State::setup),
        poll: Some(State::poll),
        on_key: Some(State::key),
        ..AppSpec::new("Saturn", (1440., 900.), State::new, view::render)
    });
}
