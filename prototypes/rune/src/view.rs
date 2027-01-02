//! The element tree is built by Anomaly Rune UI from the latest validated
//! script. Stateful components live in State, independently of layout order.
mod chrome;
pub(crate) mod components;
mod dialog;
pub(crate) use dialog::{continue_from,drafts,files};
mod home;
mod menu;
mod navigation;
pub(crate) use navigation::seed;
mod palette;
pub(crate) use palette::find;
mod recent;
pub(crate) mod scripted;
#[cfg(test)]
mod tests;
use super::*;
use rune_ui::{Cursor, Drag, Phase, col, el, row};
use saturn_rune::ui::{Action, Field, Slot};
use style::{button, c, icon, label, spring, surface};

const DRAWER_BREAKPOINT: f32 = 700.;

mod book;
mod session_layout;
mod members;
pub(crate) use members::{members,owner_of,reveal_member};
pub(crate) use session_layout::{ProfileBook,configure_window,record,restore,restore_connections,update_layout,prefix,focus_member,reconcile_panes,panel_keys,sidebar_tabs,pinned,can_pin};
use session_layout::{visible,compatible};
use saturn_client::panes::{Mode,Layout,Split,MAIN,EDITOR};
fn command(mode:Mode)->&'static str{
    match mode {
        Mode::Tabs=>"tab_mode",
        Mode::Columns=>"columns",
        Mode::Grid=>"grid",
        Mode::Rows=>"rows",
    }
}

#[derive(Default)]
pub(super) struct Workspace {
    pub project: Option<String>,
    pub(crate) parts:components::Components,
    pub home: bool,
    palette: palette::Palette,
    recent: recent::Recent,
    dialog: dialog::Dialog,
    parents: HashMap<String, String>,
    root_session:Option<String>,
    book:book::Book,
    panes:Layout,
    adjusted:bool,
    pending_split:Option<Option<Mode>>,
    pub rail: Option<f32>,
    pub menu: Option<String>,
    pub inspector: bool,
    pub device: bool,
    pub last_device: bool,
    pub hide_sidebar: bool,
    compact: bool,
    pub drawer_open: bool,
    pub shell: Option<String>,
    spawning: bool,
}

pub(crate) fn show_rail(s:&mut State) {
    s.ui.hide_sidebar=false;
    if s.ui.compact {s.ui.drawer_open=true;}
}

impl State {
    fn field(&self, field: Field) -> &str {
        let session = self.active();
        match field {
            Field::Project => home::project(self).map_or("", |p| &p.name),
            Field::Thread => session.map_or("", |row| &row.title),
            Field::Branch => session.and_then(|row| row.branch.as_deref()).unwrap_or(""),
            Field::Agent => session.and_then(|row| row.agent.as_deref()).unwrap_or(""),
            Field::Model => session
                .and_then(|row| row.model_label.as_deref().or(row.model.as_deref()))
                .unwrap_or(""),
            Field::Access => session.map_or("", |row| row.access.as_str()),
            Field::View => session.map_or("", |row| row.view.as_str()),
            Field::Status => session.map_or("", |row| row.status.as_str()),
            Field::Machine | Field::Connection => {
                let key = session
                    .map(|row| self.machine(&row.id))
                    .or_else(|| home::project(self).map(|p| self.machine(&p.id)))
                    .unwrap_or_default();
                let machine = self.machines.iter().find(|m| m.key == key);
                if field == Field::Machine {
                    machine.map_or(key, |m| &m.name)
                } else if self.sample {
                    "sample"
                } else if machine.is_some_and(|m| m.online) {
                    "online"
                } else {
                    "offline"
                }
            }
        }
    }

    fn invoke(&mut self, action: Action, tx: &mut Tx) {
        match action {
            Action::Workspace(action) => self.dispatch(&action, tx),
            Action::PackageEditor{command,origin} => editor::package_action(self,&command,&origin,tx),
            Action::Plugins => self.dispatch("plugins", tx),
            Action::Reload => self.dispatch("reload", tx),
            Action::ToggleSidebar => self.dispatch("toggle_sidebar", tx),
            Action::Composer => self.dispatch("new_thread", tx),
            Action::FocusInput => self.dispatch("focus_input", tx),
            Action::ScrollToEnd => chat::scroll_to_end(tx),
        }
    }

    pub(crate) fn attach_shell(&mut self, id: &str, tx: &mut Tx) {
        if !self
            .sessions
            .iter()
            .any(|row| row.id == id && row.view == saturn_base::protocol::SessionView::Terminal)
        {
            return;
        }
        if self.active.is_none() || !self.root.has_slot(Slot::Editor) || !compatible(self,id) {
            self.open(id, tx);
            terminal::focus_id(self,id,tx);
            return;
        }
        let placement=self.ui.pending_split.take();
        if placement.is_some() || !self.ui.panes.panes.iter().any(|key|key==id){
            self.ui.place(id,placement);
        }else{self.ui.focus(id);}
        self.page.clear();
        restore_connections(self,tx);
    }
    pub(crate) fn workspace_session(&self)->Option<&Session>{
        let id=self.ui.root_session.as_ref().or(self.active.as_ref())?;
        self.sessions.iter().find(|row|&row.id==id)
    }
    fn focused_session(&self)->Option<&Session>{
        let key = visible(self).active;
        match key.as_str() {
            MAIN => self.workspace_session(),
            EDITOR => self.active(),
            _ => self.sessions.iter().find(|row| row.id == key),
        }
    }
    fn chat_pane(&self,id:&str)->bool{
        self.sessions.iter().any(|session|session.id==id && session.view==saturn_base::protocol::SessionView::Chat)
    }
    fn terminal_session(&self) -> bool {
        self.workspace_session()
            .is_some_and(|s| s.view == saturn_base::protocol::SessionView::Terminal)
    }
    fn spawn_shell(&mut self, tx: &mut Tx) {
        if self.ui.spawning {
            return;
        }
        let Some(id) = self.active.clone() else {
            self.error = Some("Choose a thread before splitting a shell.".into());
            return;
        };
        let machine = self.machine(&id).to_owned();
        let host = machine.clone();
        let placement=self.ui.pending_split.take();
        self.ui.spawning = true;
        self.request(
            &host,
            "sessions.shellHere",
            json!({"id":id}),
            move |s, r, tx| {
                s.ui.spawning = false;
                match r
                    .and_then(|v| serde_json::from_value::<Session>(v).map_err(|e| e.to_string()))
                {
                    Ok(row) => {
                        let shell = row.id.clone();
                        s.put_session(&machine, row);
                        if s.active.as_ref() == Some(&id) {
                            s.ui.pending_split=placement;
                            s.attach_shell(&shell, tx);
                            s.ui.pending_split=None;
                        }
                    }
                    Err(e) => s.error = Some(e),
                }
            },
        );
        tx.request_poll();
    }

    pub fn dispatch(&mut self, action: &str, tx: &mut Tx) {
        let action=saturn_rune::commands::target(action);
        self.commands.navigation.dispatched(action);
        let old = self.ui.menu.take();
        let navigating = action.starts_with("nav.") || action.starts_with("thread.") || action.starts_with("focus:");
        if self.ui.drawer_open && action != "toggle_sidebar" && !navigating {
            self.ui.drawer_open = false;
            if action == "dismiss" {
                tx.instant();
                return;
            }
        }
        if dialog::dispatch(self, action, tx) || editor::action(self,action,tx)
            || commands::dispatch(self,action,tx) || navigation::dispatch(self,action,tx) {
            tx.instant();
            return;
        }
        match action {
            "close_session"|"project" => self.home(None, tx),
            name if name.starts_with("project:") => {
                self.home(Some(name[8..].to_string()), tx);
                pages::select_project(self);
            }
            name if name.starts_with("open:") => self.open(&name[5..], tx),
            "copy_title" | "copy_branch" => {
                if let Some(row) = self.active() {
                    let name = if action == "copy_title" {
                        &row.title
                    } else {
                        row.branch.as_ref().unwrap_or(&row.repo)
                    };
                    tx.copy(name);
                }
            }
            "search" if !components::disabled(self,"palette") =>palette::open(self,tx),
            "search"|"layout.inspect"=>settings::open(self,"components",tx),
            name if name.starts_with("desktop-profile:")=>settings::profiles::choose(self,&name[16..],tx),
            name if name.starts_with("panel:")=>desktop::open(self,&name[6..],tx),
            "new_shell" => {
                if let Some(id) = home::project(self).map(|p|p.id.clone()) {
                    home::shell(self, &id, tx);
                }
            }
            "terminal" => self.spawn_shell(tx),
            "focus_terminal" => {
                if let Some(id) = self.ui.shell.clone() {
                    self.attach_shell(&id, tx);
                }
            }
            "close_terminal" => {
                if let Some(id)=self.ui.shell.clone(){
                    session_layout::remove(self,&id,tx);
                }
            }
            name if name.starts_with("close-pane:")=>{
                let id=&name[11..];
                session_layout::remove(self,id,tx);
            }
            name if name.starts_with("attach:")=>session_layout::attach(self,&name[7..],tx),
            name if name.starts_with("terminal:") => self.attach_shell(&name[9..], tx),
            "focus_input" => session_layout::focus_input(self,tx),
            "scroll_to_end" => chat::scroll_to_end(tx),
            "session.changes" => {
                if self.focused_session().is_some_and(|r| self.active.as_ref()==Some(&r.id) && self.chat_pane(&r.id)) {
                    chat::workspace::show(self,tx);
                } else {
                    self.error=Some("Focus a chat to review its workspace.".into());
                }
            }
            "session.stop" | "session.restart" | "session.archive" => {
                let Some(id) = self.focused_session().map(|r|r.id.clone()) else {
                    self.error=Some("Choose a chat or terminal first.".into());
                    return;
                };
                let intent=match action {
                    "session.stop"=>environments::Process::Stop,
                    "session.restart"=>environments::Process::Restart,
                    _=>environments::Process::Archive,
                };
                environments::confirm_process(self,&id,intent,tx);
            }
            "dismiss_notice" => self.notice = None,
            "toggle_sidebar" => {
                if self.ui.compact {
                    self.ui.drawer_open = !self.ui.drawer_open;
                } else {
                    self.ui.hide_sidebar = !self.ui.hide_sidebar;
                }
            }
            page if saturn_rune::ui::view_surface(page).is_some_and(|spec|spec.page()) => {
                if page == "design" {
                    self.design.panel = false;
                }
                self.page = action.to_owned();
                if pages::enabled(self) {
                    pages::open(self, tx);
                } else {
                    self.page.clear();
                }
            }
            "machines" | "hub.history" | "sync" | "pair" | "terminals" | "updates" => environments::open(self, action, tx),
            "settings" => settings::open(self, "", tx),
            name if name.starts_with("settings:") => settings::open(self, &name[9..], tx),
            "plugins" => settings::open(self, "plugins", tx),
            name if name.starts_with("package:") => settings::packages::open(self, &name[8..],tx),
            "usage" => {
                self.page = action.to_owned();
                usage::open(self, tx);
            }
            "device" => {
                self.ui.device = !self.ui.device || !self.page.is_empty();
                self.page.clear();
                self.ui.last_device = self.ui.device;
                if self.ui.device {
                    device::open(self, tx);
                } else {
                    device::close(self, tx);
                }
            }
            "inspector" if components::disabled(self,"inspector")=>self.notice=Some("The active layout hides the inspector.".into()),
            "inspector" => {
                self.ui.last_device = self.ui.inspector;
                self.ui.inspector = !self.ui.inspector;
                if self.ui.inspector {
                    inspector::open(self, tx);
                } else {
                    inspector::close(self, tx);
                }
            }
            "chat" => {
                self.page.clear();
                self.ui.panes.zoom = false;
                self.ui.focus(MAIN);
            }
            "editor" | "open_editor" | "close_editor" => {
                self.page.clear();
                if action=="close_editor" || (action=="editor" && self.ui.editor_open()){
                    self.ui.remove(EDITOR);
                }else{
                    let placement=self.ui.pending_split.take();
                    self.ui.place(EDITOR,placement);
                    tx.focus_when_shown("editor-code",false);
                }
            }
            "focus_editor" => {
                self.page.clear();
                if !self.ui.editor_open(){self.ui.place(EDITOR,None);}
                self.ui.focus(EDITOR);
                tx.focus_when_shown("editor-code", false);
            }
            "chat.find" => {
                if chat::conversation::available(self) {
                    self.page.clear();
                    if self.ui.root_session==self.active {self.ui.focus(MAIN);}
                    else if let Some(id)=self.active.clone(){self.ui.focus(&id);}
                }
                chat::conversation::open(self,None,tx);
            }
            "focus_chat" => {
                self.page.clear();
                if let Some(root)=self.ui.root_session.clone(){self.open(&root,tx);}
                else{self.ui.focus(MAIN);chat::focus(tx);}
            }
            "zoom" => self.ui.panes.zoom = !self.ui.panes.zoom,
            "zoom_chat" => {
                self.dispatch("focus_chat",tx);
                self.ui.panes.zoom = true;
            }
            "reload" => settings::scripts::reload(self, tx),
            "dismiss_error" => self.error = None,
            "tabs" | "layout" | "more" => {
                if old.as_deref() != Some(action) && !components::disabled(self,"menu") {
                    self.ui.menu = Some(action.into());
                    tx.focus_when_shown("action-menu", true);
                }
            }
            "columns" | "rows" | "grid" | "tab_mode" => {
                self.ui.panes.mode = match action {
                    "columns" => Mode::Columns,
                    "rows" => Mode::Rows,
                    "grid" => Mode::Grid,
                    _ => Mode::Tabs,
                };
                self.ui.panes.zoom = false;
                self.ui.adjusted=true;
            }
            "dismiss" => {
                if old.is_none() {
                    chat::dismiss(self);
                    if !self.page.is_empty() {
                        self.page.clear();
                    } else {
                        self.ui.panes.zoom = false;
                    }
                }
            }
            _ => self.error = Some(format!("Unknown workspace command {action}")),
        }
        tx.instant();
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Axis {
    Root,
    Row,
    Column,
}

struct Frame<'a> {
    s: &'a State,
    cx: &'a mut Cx<State>,
    rail: f32,
    rail_right: bool,
    drawer_width: Option<f32>,
    page_rendered: bool,
    window: Split,
    show_chat: bool,
    show_editor: bool,
    narrow: bool,
    dock_width: f32,
    docked: bool,
    button: usize,
}

fn sidebar_config(node: &Node) -> Option<(Option<u32>, bool)> {
    match node {
        Node::Width(w, child) => sidebar_config(child).map(|(_, right)| (Some(*w), right)),
        Node::Row(nodes) | Node::Column(nodes) => {
            nodes.iter().enumerate().find_map(|(i, child)| {
                sidebar_config(child).map(|(width, right)| {
                    (width, right || (i != 0 && matches!(node, Node::Row(_))))
                })
            })
        }
        Node::Slot(Slot::Sidebar) => Some((None, false)),
        _ => None,
    }
}

impl<'a> Frame<'a> {
    fn new(s: &'a State, cx: &'a mut Cx<State>) -> Self {
        let (width, _) = cx.window_size();
        let sidebar = sidebar_config(&s.root).filter(|_|!components::disabled(s,"sidebar"));
        let mut show_chat = s.root.has_slot(Slot::Chat);
        let mut show_editor = s.root.has_slot(Slot::Editor)
            && (s.ui.editor_open() || s.ui.shell.is_some() || !show_chat);
        let side_width =
            s.ui.rail
                .unwrap_or_else(|| sidebar.and_then(|(w, _)| w).unwrap_or(270) as f32);
        let compact = width < DRAWER_BREAKPOINT && (show_chat || show_editor);
        let drawer_width = (sidebar.is_some() && compact && s.ui.drawer_open)
            .then(|| side_width.clamp(200., (width - 48.).max(200.)));
        let rail =
            if sidebar.is_none() || (show_chat || show_editor) && (compact || s.ui.hide_sidebar) {
                0.
            } else if show_chat || show_editor {
                side_width.min(width - 360.)
            } else {
                side_width.min(width)
            };
        let requested = browser::width(s,width-rail) + design::panel::width(s,width-rail) + 370. * (usize::from(s.ui.inspector && !components::disabled(s,"inspector")) + usize::from(s.ui.device)) as f32;
        let dock_width = if width - rail - requested < 350. {
            0.
        } else {
            requested
        };
        let narrow = width - rail - dock_width < 720.;
        let layout=visible(s);
        let mut window=layout.window();
        if (layout.zoom || narrow) && window.panes.len()>1{
            window.panes.retain(|p|p==&layout.active);
        }
        show_chat &=window.panes.iter().any(|p|p==MAIN);
        show_editor &=window.panes.iter().any(|p|p==EDITOR) || !s.root.has_slot(Slot::Chat);
        Self {
            s,
            cx,
            rail,
            dock_width,
            docked: false,
            rail_right: sidebar.is_some_and(|(_, right)| right),
            drawer_width,
            page_rendered: false,
            window,
            show_chat,
            show_editor,
            narrow,
            button: 0,
        }
    }

    fn node(&mut self, node: &Node, axis: Axis, width: Option<u32>, weight: f32) -> Option<El> {
        let s = self.s;
        let t = &s.theme;
        let sized = |e: El| match width {
            Some(w) => e.w(w as f32),
            None => e,
        };
        let fit = |e: El| {
            let e = e.min_w(0.).min_h(0.);
            match axis {
                Axis::Root => sized(e.w_full().h_full()),
                Axis::Row if width.is_some() => sized(e.h_full()),
                Axis::Row => e.w(0.).grow(weight).h_full(),
                Axis::Column => sized(e.h(0.).grow(weight).w_full()),
            }
        };
        if !node.has_slot(Slot::Sidebar)
            && (node.has_slot(Slot::Chat) || node.has_slot(Slot::Editor))
        {
            // Flat layouts can put chat and editor on opposite sides of
            // the rail. Mount the active page only once across both subtrees.
            if self.page_rendered {
                return None;
            }
            let page = match s.page.as_str() {
                "settings" => Some(if matches!(s.settings.tab.as_str(),"layout"|"components"|"plugins"|"rune"){settings::render(s,self.cx)}else{components::decorate(s,"settings",settings::render(s,self.cx))}),
                name if name.starts_with("panel:")=>Some(components::decorate(s,"panel",desktop::render(s,&name[6..]))),
                "threads"=>Some(sidebar::history::render(s,self.cx)),
                "usage" => Some(usage::render(s, self.cx)),
                _ if pages::enabled(s) && !design::panel::visible(s) => Some(pages::render(s, self.cx)),
                _ if s.active.is_none() => Some(home::render(s, self.cx)),
                _ => None,
            };
            if let Some(page) = page {
                self.page_rendered = true;
                return Some(fit(col().key("workspace-page")).child(page));
            }
        }
        Some(match node {
            Node::Width(w, child) => return self.node(child, axis, width.or(Some(*w)), weight),
            Node::Slot(Slot::Sidebar) => {
                if self.rail == 0. {
                    return None;
                }
                let inner = components::decorate(s,"sidebar",sidebar::render(s, self.cx));
                let width = self.rail;
                let right = self.rail_right;
                let drag = el()
                    .key("sidebar-divider")
                    .absolute(if right { 0. } else { (width - 4.).max(0.) }, 0.)
                    .w(4.)
                    .h_full()
                    .cursor(Cursor::ResizeColumn)
                    .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                        if d.phase == Phase::Down {
                            d.data = width;
                        }
                        let delta = if right { -d.dx } else { d.dx };
                        s.ui.rail = if d.clicks == 2 {
                            None
                        } else {
                            Some((d.data + delta).clamp(150., 720.))
                        };
                        tx.instant();
                    });
                col()
                    .key("rail-slot")
                    .w(width)
                    .h_full()
                    .child(inner)
                    .child(drag)
            }
            Node::Slot(Slot::Titlebar) => components::decorate(s,"titlebar",self.titlebar()),
            Node::Slot(Slot::Tabs) => components::decorate(s,"tabs",self.tabs()),
            Node::Slot(Slot::Chat) => {
                if !self.show_chat {
                    return None;
                }
                let mut pane = fit(col()
                    .key("chat-slot")
                    .on_press_within(|s: &mut State, tx: &mut Tx| {
                        if s.ui.root_session!=s.active && let Some(root)=s.ui.root_session.clone(){
                            s.open(&root,tx);
                        }else{s.ui.focus(MAIN);}
                    }));
                if self.window.panes.len()>1 {
                    pane = pane.child(self.caption());
                }
                let content = if s.terminal_session() {
                    components::decorate(s,"terminal",terminal::render(s,self.cx))
                } else if s.ui.root_session!=s.active && let Some(id)=&s.ui.root_session{
                    components::decorate_text(s,"chat",chat::background(s,id),id,"","")
                } else {
                    components::decorate(s,"chat",chat::render(s,self.cx))
                };
                pane.child(col().w_full().h(0.).min_h(0.).grow(1.).child(content))
            }
            Node::Slot(Slot::Editor) => {
                if !self.show_editor {
                    return None;
                }
                fit(self.auxiliary(None))
            }
            Node::Row(items) | Node::Column(items) => {
                let row_axis = matches!(node, Node::Row(_));
                let pair = items.len() == 2
                    && node.has_slot(Slot::Chat)
                    && node.has_slot(Slot::Editor)
                    && !node.has_slot(Slot::Sidebar)
                    && !node.has_slot(Slot::Titlebar)
                    && !node.has_slot(Slot::Tabs)
                    && items[0].has_slot(Slot::Chat) != items[0].has_slot(Slot::Editor);
                if pair {
                    let panes=self.paired(items)?;
                    let content=components::decorate(s,"splits",panes);
                    return Some(fit(if s.ui.inspector || s.ui.device || browser::visible(s) || design::panel::visible(s) {self.dock(content)}else{content}));
                }
                let has_views = [Slot::Chat, Slot::Sidebar, Slot::Editor]
                    .iter()
                    .any(|slot| node.has_slot(*slot));
                let main = node.has_slot(Slot::Titlebar) && !node.has_slot(Slot::Sidebar);
                let mut group = if row_axis {
                    row()
                } else if main {
                    surface(t)
                } else {
                    col()
                };
                group = if has_views {
                    fit(group)
                } else if node.has_slot(Slot::Titlebar) || node.has_slot(Slot::Tabs) {
                    sized(group)
                } else {
                    if row_axis {
                        group = group.center_y().clip_x();
                    }
                    sized(group.gap(8.).px(8.).py(8.).fill(c(t.panel)))
                };
                let flow = if row_axis { Axis::Row } else { Axis::Column };
                let mut count = 0;
                for child in items{
                    if let Some(view)=self.node(child,flow,None,1.){
                        group=group.child(view);
                        count+=1;
                    }
                }
                if count==0{return None;}
                group
            }
            Node::Widget(_)=>sized(components::root_widget(s,node)?),
            leaf => sized(scripted::item(
                s,
                leaf,
                self.cx.window_width(),
                Some(&mut self.button),
            )?),
        })
    }

    fn paired(&mut self,items:&[Node])->Option<El>{
        let s=self.s;
        let window=self.window.clone();
        let n=window.panes.len();
        if n==0{return None;}
        let horizontal=window.mode!=Mode::Rows;
        let grid=window.mode==Mode::Grid && n>2;
        let columns=if grid{window.columns()}else{n};
        let chat=usize::from(!items[0].has_slot(Slot::Chat));
        let axis=if horizontal{Axis::Row}else{Axis::Column};
        let mut rows=col().min_w(0.).min_h(0.);
        for (r,chunk) in window.panes.chunks(columns).enumerate(){
            let mut line=if horizontal{row()}else{col()};
            for (i,key) in chunk.iter().enumerate(){
                let grow=if n!=2{1.}else if i==0{window.ratio}else{100.-window.ratio};
                let cell=match key.as_str(){
                    MAIN=>self.node(&items[chat],axis,None,grow),
                    EDITOR=>self.node(&items[1-chat],axis,None,grow),
                    _=>{
                        let pane=self.auxiliary(Some(key)).min_w(0.).min_h(0.).grow(grow);
                        Some(if horizontal{pane.h_full().w(0.)}else{pane.w_full().h(0.)})
                    }
                };
                if let Some(cell)=cell{
                    if i>0 {
                        let divider=if n==2{self.divider(horizontal,window.ratio)}
                            else if horizontal{el().fill(c(s.theme.divider)).w(1.).h_full()}
                            else{el().fill(c(s.theme.divider)).h(1.).w_full()};
                        line=line.child(divider);
                    }
                    line=line.child(cell);
                }
            }
            if !grid{return Some(line);}
            if r>0{rows=rows.child(el().fill(c(s.theme.divider)).h(1.).w_full());}
            rows=rows.child(line.w_full().h(0.).grow(1.));
        }
        Some(rows)
    }

    fn plugin_bar(&mut self, slot: extensions::Slot) -> Option<El> {
        let (id, node) = self.s.extensions.node(slot)?;
        let edge = if slot == extensions::Slot::Toolbar {
            [0., 0., 1., 0.]
        } else {
            [1., 0., 0., 0.]
        };
        scripted::bar(self.s, node, self.cx.window_width(), Some(&mut self.button)).map(|row| {
            row.key(format!("extension-bar-{id}"))
                .border_sides(edge, c(self.s.theme.divider))
        })
    }

    fn auxiliary(&mut self, shell:Option<&str>) -> El {
        let s=self.s;
        let Some(id)=shell else{
            return col().key("editor-slot")
                .on_press_within(|s:&mut State,_:&mut Tx|s.ui.focus(EDITOR))
                .child(components::decorate(s,"editor",editor::render(s,self.cx)));
        };
        let target=id.to_owned();
        if let Some((panel,_,_))=s.desktop.pane(id){
            return col().key(format!("pane-{id}")).min_w(0.).min_h(0.)
                .on_press_within(move|s:&mut State,_:&mut Tx|s.ui.focus(&target))
                .child(components::decorate_text(s,"panel",desktop::render(s,panel),id,"",""));
        }
        if s.chat_pane(id){
            let mut pane=col().key(format!("side-chat-{id}")).min_h(0.).min_w(0.)
                .on_press_within(move|s:&mut State,tx:&mut Tx|{
                    if s.active.as_deref()!=Some(&target){s.open(&target,tx);}
                    else{s.ui.focus(&target);}
                });
            if self.window.panes.len()>1{
                let t=&s.theme;
                let title=s.sessions.iter().find(|session|session.id==id).map_or("Side chat",|r|r.title.as_str());
                let selected=s.ui.panes.active==id;
                pane=pane.child(button(format!("chat-caption-{id}"),"Focus side chat",format!("open:{id}"))
                    .w_full().h(t.caption_height).px(13.).gap(7.).radius(0.)
                    .fill(c(if selected{t.active_caption}else{t.side}))
                    .child(icon("chat",13.,t.accent))
                    .child(label(title,t.small_font,450.,if selected{t.text}else{t.muted}).truncate()));
            }
            let content=if s.active.as_deref()==Some(id){components::decorate(s,"chat",chat::render(s,self.cx))}
                else{components::decorate_text(s,"chat",chat::background(s,id),id,"","")};
            return pane.child(col().w_full().h(0.).grow(1.).min_h(0.).child(content));
        }
        let first=s.ui.panes.panes.iter().find(|p|p.as_str()!=MAIN && p.as_str()!=EDITOR && !s.chat_pane(p) && s.desktop.pane(p).is_none());
        let mut pane=col().key(if first.is_some_and(|p|p==id){"terminal-slot".into()}else{format!("terminal-slot-{id}")})
            .on_press_within(move|s:&mut State,_:&mut Tx|{
                s.ui.focus(&target);
                s.ui.shell=Some(target.clone());
            });
        if self.window.panes.len()>1{
            pane=pane.child(self.terminal_caption(id));
        }
        pane.child(col().w_full().h(0.).grow(1.).min_h(0.).child(
            components::decorate_text(s,"terminal",terminal::render_id(s,id),id,"","")))
    }

    fn dock(&mut self, main: El) -> El {
        self.docked=true;
        let s = self.s;
        let width = (self.cx.window_width() - self.rail).min(370.);
        let overlay = self.dock_width == 0.;
        let mut group = row().child(main.h_full().w(0.).grow(1.));
        let show_both = !overlay || !s.ui.device || !s.ui.inspector;
        for (key, enabled) in [
            (
                "device-slot",
                s.ui.device && (show_both || s.ui.last_device),
            ),
            (
                "inspector-slot",
                s.ui.inspector && (show_both || !s.ui.last_device),
            ),
        ] {
            if !enabled {
                continue;
            }
            let body = if key == "device-slot" {
                device::render(s, self.cx)
            } else {
                components::decorate(s,"inspector",inspector::render(s, self.cx))
            };
            let panel = col()
                .key(key)
                .h_full()
                .w(width)
                .min_h(0.)
                .clip_x()
                .fill(c(s.theme.side))
                .child(body);
            group = group.child(if overlay {
                panel.pin(None, Some(0.), Some(0.), None)
            } else {
                panel
            });
        }
        let space = self.cx.window_width() - self.rail;
        let group = browser::dock(s, space, group, overlay);
        design::panel::dock(s, self.cx, space, group, overlay)
    }

    fn divider(&self, horizontal: bool, ratio: f32) -> El {
        let t = &self.s.theme;
        let (w, h) = self.cx.window_size();
        let extent = if horizontal {
            w - self.rail - self.dock_width
        } else {
            h - t.titlebar_height - t.tabs_height
        };
        let bar = el()
            .key("pane-divider")
            .fill(c(0x424347))
            .hover(c(t.space))
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                if d.phase == Phase::Down {
                    d.data = ratio;
                }
                let delta = if horizontal { d.dx } else { d.dy };
                let value=if d.clicks==2{s.theme.split}else{d.data+delta*100./(extent-2.).max(1.)};
                s.ui.panes.resize(value);
                s.ui.adjusted=true;
                tx.instant();
            });
        if horizontal {
            bar.w(2.).h_full().cursor(Cursor::ResizeColumn)
        } else {
            bar.w_full().h(2.).cursor(Cursor::ResizeRow)
        }
    }
}

fn shade(h: f32) -> El {
    col()
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .items_center()
        .pt(h * 0.12)
        .pb(18.)
        .fill(c(0x000000).alpha(0.52))
}

pub fn overlay_open(s: &State) -> bool {
    recent::opened(s) || editor::picker_open(s) || chat::prompt::visible(s) || s.chat.markdown.visible() || chat::picture_open(s) || chat::rewind::visible(s) || chat::handoff::visible(s) || chat::links::visible(s) || sidebar::modal_open(s) || s.ui.menu.is_some() || s.ui.dialog.visible() || s.ui.palette.open || environments::visible(s) || s.media.overlay_open() || browser::overlay(s) || inspector::workers::visible(s)
}

pub(crate) fn dismiss_custom(s:&mut State,key:&KeyEvent,tx:&mut Tx)->bool{
    if key.key!=Key::Escape{return false;}
    if s.ui.menu.is_some() && !components::wraps(s,"menu"){
        s.ui.menu=None;
    }else if s.ui.palette.open && !components::wraps(s,"palette"){
        palette::close(s,tx);
    }else{return false;}
    tx.instant();
    true
}

pub fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut dirty=false;
    if s.ui.menu.is_some() && components::disabled(s,"menu"){
        s.ui.menu=None;
        dirty=true;
    }
    if s.ui.palette.open && components::disabled(s,"palette"){
        palette::close(s,tx);
        dirty=true;
    }
    dirty | settings::tick(s,tx) | recent::tick(s,tx) | s.chat.markdown.poll(now,tx) | chat::picture_tick(s,tx) | chat::prompt::tick(s,tx) | sidebar::history::tick(s,now,tx) | sidebar::tick(s,tx) | palette::tick(s, now, tx) | environments::tick(s, now, tx) | dialog::tick(s, now, tx)
}

pub(crate) fn preview(s:&mut State,key:&KeyEvent,tx:&mut Tx)->bool {
    sidebar::dismiss_hint(s);
    if recent::key(s,key,tx){return true;}
    if key.key==Key::Escape && !overlay_open(s) && s.commands.mode.is_none() && !s.commands.navigation.help_open() && !tx.text_focused() && sidebar::keyboard::cancel(s,tx){return true;}
    commands::preview(s,key,tx)
}

pub fn render(s: &State, cx: &mut Cx<State>) -> El {
    cx.press_on_return();
    cx.tab_into_view();
    settings::host(s,cx);
    let t = &s.theme;
    let mut frame = Frame::new(s, cx);
    // A sidebar-only script has no workspace slot to mount Settings in.
    // Keep Edit layout reachable even while previewing such a script.
    let tree =
        if s.page == "settings" && !s.root.has_slot(Slot::Chat) && !s.root.has_slot(Slot::Editor) {
            col()
                .key("workspace-page")
                .w_full()
                .h_full()
                .child(settings::render(s, frame.cx))
        } else {
            frame.node(&s.root, Axis::Root, None, 1.).unwrap_or_else(el)
        };
    // A custom layout can omit the stock chat/editor pair entirely.
    // Keep an explicitly opened dock reachable in that layout as well.
    let tree=if !frame.docked && ((s.page.is_empty() && (browser::visible(s) || s.ui.inspector || s.ui.device)) || design::panel::visible(s)) {
        frame.dock(tree).w_full().h_full()
    }else{tree};
    let mut root = col()
        .key("saturn")
        .on_layout(|s: &mut State, [_, _, width, _]| {
            s.ui.compact = width < DRAWER_BREAKPOINT;
            if !s.ui.compact {
                s.ui.drawer_open = false;
            }
        })
        .w_full()
        .h_full()
        .fill(c(t.background));
    if let Some(bar) = media::bar(s, frame.cx.window_width()) {
        root = root.child(bar);
    }
    if let Some(bar) = frame.plugin_bar(extensions::Slot::Toolbar) {
        root = root.child(bar);
    }
    root = root.child(
        col()
            .key("workspace")
            .w_full()
            .h(0.)
            .grow(1.)
            .min_h(0.)
            .child(components::decorate(s,"root",tree)),
    );
    if let Some(bar) = frame.plugin_bar(extensions::Slot::Statusbar) {
        root = root.child(components::decorate(s,"status",bar));
    }else if components::active(s,"status"){
        root=root.child(components::decorate(s,"status",el()));
    }
    if let Some(width) = frame.drawer_width {
        let x = if frame.rail_right {
            frame.cx.window_width() - width
        } else {
            0.
        };
        let scrim = el()
            .key("dismiss-sidebar")
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .fill(c(0x000000).alpha(0.5))
            .on_press(|s: &mut State, tx: &mut Tx| s.dispatch("dismiss", tx));
        let drawer = col()
            .key("rail-slot")
            .absolute(x, 0.)
            .w(width)
            .h_full()
            .child(components::decorate(s,"sidebar",sidebar::render(s,frame.cx)));
        root = root.child(scrim).child(drawer);
    }
    if let Some(card)=sidebar::preview(s,frame.cx){root=root.child(card);}
    if let Some(dialog) = browser::modal(s,frame.cx){root=root.child(dialog);}
    if let Some(dialog) = inspector::workers::render(s,frame.cx){root=root.child(dialog);}
    if let Some(name) = &s.ui.menu {
        root = root.child(components::overlay(s,"menu",menu::render(s, name, frame.cx)));
    }
    if let Some(popup) = recent::render(s, frame.cx) {root=root.child(popup);}
    if let Some(popup) = palette::render(s, frame.cx) {
        root = root.child(components::overlay(s,"palette",popup));
    }
    if let Some(popup) = dialog::render(s, frame.cx) {
        root = root.child(popup);
    }
    if let Some(popup) = environments::render(s, frame.cx) {
        root = root.child(popup);
    }
    if let Some(popup) = sidebar::modal(s, frame.cx) {
        root = root.child(popup);
    }
    if let Some(popup) = chat::markdown::modal(s, frame.cx) { root=root.child(popup); }
    if let Some(popup) = chat::picture_modal(s, frame.cx) {root=root.child(popup);}
    if let Some(popup) = chat::prompt::modal(s, frame.cx) {root=root.child(popup);}
    if let Some(popup) = chat::rewind::modal(s, frame.cx) {root=root.child(popup);}
    if let Some(popup) = chat::handoff::modal(s, frame.cx) {root=root.child(popup);}
    if let Some(popup) = chat::links::modal(s, frame.cx) {
        root = root.child(popup);
    }
    if let Some(popup) = media::overlay(s, frame.cx) {
        root = root.child(popup);
    }
    if let Some(popup) = editor::picker_modal(s, frame.cx) {
        root = root.child(popup);
    }
    if let Some(problem) = s.diagnostic.as_ref().or(s.error.as_ref()) {
        let action = if s.diagnostic.is_some() {
            "reload"
        } else {
            "dismiss_error"
        };
        root = root.child(
            button("diagnostic", problem, action)
                .w_full()
                .h(44.)
                .radius(0.)
                .px(15.)
                .fill(c(t.error_panel))
                .child(
                    label(
                        problem
                            .lines()
                            .take(4)
                            .map(str::trim)
                            .collect::<Vec<_>>()
                            .join("  "),
                        13.,
                        500.,
                        t.text,
                    )
                    .min_w(0.)
                    .grow(1.)
                    .truncate(),
                )
                .child(icon(
                    if s.diagnostic.is_some() {
                        "refresh"
                    } else {
                        "x"
                    },
                    15.,
                    t.text,
                )),
        );
    }
    if let Some(note) = s.notice.as_ref() {
        root = root.child(
            components::decorate_text(s,"notification",button("notice", note, "dismiss_notice")
                .w_full()
                .h(36.)
                .radius(0.)
                .px(15.)
                .fill(c(t.selected))
                .child(label(note, 13., 500., t.text).truncate())
                .child(spring())
                .child(icon("x", 14., t.muted)),"","notice",note),
        );
    }
    if let Some(hint)=commands::feedback(s){root=root.child(hint);}
    root=root
        .on_window_focus(|s:&mut State,focused,tx|{if !focused{sidebar::dismiss_hint(s);recent::cancel(s,tx);}})
        .on_any_press(|s:&mut State,_,_,_| {
            sidebar::dismiss_hint(s);
            s.commands.mode=None;
            commands::reset_navigation(s);
        })
        .on_key_preview(preview);
    if settings::scripts::previewing(s) {
        root = root
            .child(settings::scripts::preview_bar(s, frame.cx.window_width()));
    }
    root
}
