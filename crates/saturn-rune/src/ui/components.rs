//! Public desktop component contract. No native object, borrowed text or
//! resource handle enters Rune. Only a bounded, inert description is produced.
use super::*;
use crate::{actions::Data, package};
use std::collections::BTreeSet;
use serde::Serialize;

#[derive(Debug,Clone,Copy,Serialize)]
pub struct Surface {
    pub id:&'static str,
    pub state:&'static str,
    pub actions:&'static str,
    pub optional:bool,
    pub default:&'static str,
    pub fallback:&'static str,
    pub renderers:&'static [&'static str],
}

macro_rules! catalog {
    ($(($id:literal,$state:literal,$actions:literal,$optional:literal)),*$(,)?)=>{
        pub const SURFACES:&[Surface]=&[$(Surface{id:$id,state:$state,actions:$actions,optional:$optional,
            default:concat!("native.",$id),fallback:"native",renderers:&["desktop"]}),*];
    }
}
#[rustfmt::skip]
catalog! {
    ("root","projects, sessions, layout","layout.reset, config.inspect",false),
    ("sidebar","projects, sessions, connection","open, new_thread, search",true),
    ("navigation","installed views, counts","view.*, plugins",true),
    ("status","machine, branch, usage, pending approvals","usage, machines",true),
    ("titlebar","thread, branch, machine","more, inspector, editor",true),
    ("tabs","focused tab, order, zoom","tab.next, tab.prev, zoom",true),
    ("splits","pane ratios, orientation","pane.mode, pane.hide",true),
    ("palette","commands, shortcuts","palette, config.inspect",true),
    ("browser","browser.active, browser.hasPage","browser, browser.address, browser.settings",true),
    ("browser.toolbar","browser.loading, browser.back, browser.forward","browser.address, browser.back, browser.forward, browser.reload, browser.find",true),
    ("browser.status","browser.zoom, browser.picking","browser.pick, browser.annotate, browser.screenshot, browser.devtools",true),
    ("inspector","recent tests, services","test.first, test.results, services",true),
    ("menu","focused pane, session","more, tabs, layout",true),
    ("notification","message","config.diagnostics",true),
    ("settings","preferences, distribution","keys.help, plugins",true),
    ("chat","thread, message history","focus_input, scroll_to_end",true),
    ("message","message.text, message.role","focus_input",true),
    ("tool","message.text, message.role","scroll_to_end",true),
    ("composer","draft, model, pending approvals","focus_input, side_chat",true),
    ("terminal","connection, session","focus_terminal, close_terminal",true),
    ("editor","active file, selections","editor.*, focus_editor",true),
    ("panel","focused project, package results","submit, refresh",true),
    ("view.tasks","project documents, issues, team spaces","view.board, focus_chat",true),
    ("view.bots","schedules, targets, run history","view.bots, focus_chat",true),
    ("view.review","pull requests, filters, diff","view.forge, focus_chat",true),
    ("view.wiki","project pages, history","view.wiki, focus_chat",true),
    ("view.skills","skill list, active skill","view.skills, focus_chat",true),
    ("view.design","project, boards and revisions","design, focus_chat",true),
    ("view.services","repository services, logs","services",true),
    ("view.workers","worker hosts, capacity, queue","workers",true),
}

impl Surface {
    /// A named feature can declare its own native view without getting
    /// permission to replace unrelated parts of the desktop.
    pub fn view(&self)->Option<&'static str>{
        if self.id=="browser" {Some("browser")} else {self.id.strip_prefix("view.")}
    }

    /// The native renderer can only use a service that is actually
    /// registered. A private planner sharing the same page ID may not
    /// implement the Markdown interface at all.
    pub fn service(&self)->Option<&'static str>{
        match self.view()? {
            "tasks"=>Some("board.list"),
            "bots"=>Some("bots.list"),
            "review"=>Some("forge.get"),
            "wiki"|"skills"=>Some("wiki.pages"),
            "design"=>Some("design.read"),
            "services"=>Some("services.get"),
            _=>None,
        }
    }

    /// Docked tools and dialogs have different layout and dismissal rules.
    pub fn page(&self)->bool {
        matches!(self.view(),Some("tasks"|"bots"|"review"|"wiki"|"skills"|"design"))
    }
}

pub fn view_surface(id:&str)->Option<&'static Surface>{
    SURFACES.iter().find(|spec|spec.view()==Some(id))
}

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Component {
    pub content: Option<Node>,
    pub source: String,
}

#[derive(Debug,Clone,PartialEq,Eq)]
pub enum Widget {
    Native,
    Style {name:String,child:Box<Node>},
    Markdown(String),
    Named {id:String,name:String,child:Box<Node>},
    Input {id:String,placeholder:String},
    Read(String),
    Visible {selector:String,child:Box<Node>},
    Selected {action:String,child:Box<Node>},
    List {id:String,selector:String,item:Box<Node>},
    Tabs {id:String,titles:Vec<String>,pages:Vec<Node>},
    Stack {id:String, children:Vec<Node>},
    Menu {id:String,title:String,items:Box<Node>},
    Panel {id:String,name:String,icon:String,query:String,body:Box<Node>},
    Submit {label:String,command:String,fields:BTreeMap<String,String>},
}

impl Widget {
    pub fn children(&self)->&[Node]{
        match self {
            Self::Named{child,..}|Self::Style{child,..}|Self::Visible{child,..}|Self::Selected{child,..}
            |Self::Menu{items:child,..}|Self::List{item:child,..}|Self::Panel{body:child,..}=>std::slice::from_ref(child.as_ref()),
            Self::Tabs{pages,..}|Self::Stack{children:pages,..}=>pages,
            _=>&[],
        }
    }

    pub fn id(&self)->Option<&str>{
        match self {
            Self::Named{id,..}|Self::List{id,..}|Self::Tabs{id,..}|Self::Stack{id,..}|Self::Menu{id,..}
            |Self::Input{id,..}|Self::Panel{id,..}=>Some(id),_=>None,
        }
    }
}

impl Node {
    pub fn children(&self)->&[Node] {
        match self {
            Self::Row(c)|Self::Column(c)=>c,
            Self::Width(_,child)=>std::slice::from_ref(child.as_ref()),
            Self::Widget(w)=>w.children(),
            _=>&[],
        }
    }

    pub fn walk(&self,visit:&mut impl FnMut(&Node)){
        visit(self);
        for child in self.children(){child.walk(visit);}
    }

    pub fn selectors(&self)->BTreeSet<String>{
        let mut found=BTreeSet::new();
        self.walk(&mut |node|match node {
            Node::Widget(Widget::Read(key)|Widget::Markdown(key)|Widget::Visible{selector:key,..}|Widget::List{selector:key,..})=>{found.insert(key.clone());}
            Node::Widget(Widget::Submit{fields,..})=>found.extend(fields.values().filter(|v|!v.starts_with("literal.")).cloned()),
            Node::Value(f)|Node::StatusItem{field:f,..}=>{found.insert(format!("{f:?}").to_lowercase());}
            _=>{}
        });
        found
    }

    /// Public action IDs and panel-local commands referenced by this tree.
    /// This describes a declaration, without invoking any action or script.
    pub fn actions(&self)->BTreeSet<String>{
        let mut found=BTreeSet::new();
        self.walk(&mut |node|{
            let action=match node{
                Node::Button{action,..}=>match action{
                    Action::Composer=>"composer",Action::FocusInput=>"focus_input",Action::ScrollToEnd=>"scroll_to_end",
                    Action::Plugins=>"plugins",Action::Reload=>"reload",Action::ToggleSidebar=>"toggle_sidebar",
                    Action::PackageEditor{command,..}=>{
                        found.insert(format!("editor.command.{command}"));
                        return;
                    },
                    Action::Workspace(action)=>action.as_str(),
                },
                Node::Widget(Widget::Submit{command,..})=>{
                    found.insert(format!("submit {command}"));
                    return;
                },
                _=>return,
            };
            found.insert(crate::commands::canonical(action).to_owned());
        });
        found
    }
}

fn surface(id:&str)->Result<&'static Surface>{
    SURFACES.iter().find(|s|s.id==id).with_context(||format!("Unknown component {id:?}"))
}

fn selector(s:&str)->bool{
    matches!(s,"thread"|"project"|"machine"|"branch"|"agent"|"model"|"view"|"status"|"connection"|
        "browser.active"|"browser.hasPage"|"browser.back"|"browser.forward"|"browser.loading"|"browser.zoom"|"browser.picking"|
        "session"|"pending"|"usage"|"tests"|"message.text"|"message.role"|"item.name"|"item.id"|"item.branch"|"online"|"draft"|"editor.path"|"rows"|"empty")
        || s.strip_prefix("row.").and_then(|i|i.parse::<u8>().ok()).is_some_and(|n|n<64)
        || s.strip_prefix("input.").is_some_and(package::id)
}

impl Builder {
    fn unique(&mut self, id:&str)->Result<()> {
        ensure!(package::id(id),"Invalid widget ID {id:?}");
        ensure!(self.identities.insert(id.into()),"Duplicate widget ID {id}");
        Ok(())
    }

    fn child(&mut self,child:Element,make:impl FnOnce(Box<Node>)->Widget)->Result<Element>{
        ensure!(child.slots.is_empty(),"Put native slots directly in the root, rows or columns");
        self.element(Node::Widget(make(Box::new(child.node))),child.depth+1,vec![])
    }

    pub(super) fn style(&mut self,name:&str,child:Element)->Result<Element>{
        ensure!(matches!(name,"heading"|"caption"|"muted"|"accent"|"mono"|"pill"|"card"|"rail"|"inset"|"section"|"bar"),
            "Unknown style {name:?}");
        if matches!(name,"heading"|"caption"|"muted"|"accent"|"mono"|"pill"){
            ensure!(matches!(child.node,Node::Text(_)|Node::Widget(Widget::Read(_))), "Text style requires text or a read selector");
        }
        self.child(child,|child|Widget::Style{name:name.into(),child})
    }

    pub(super) fn markdown(&mut self,key:&str)->Result<Element>{
        ensure!(selector(key),"Unknown Markdown source");
        self.element(Node::Widget(Widget::Markdown(key.into())),1,vec![])
    }

    pub(super) fn native(&mut self)->Result<Element>{
        self.element(Node::Widget(Widget::Native),1,vec![])
    }

    pub(super) fn provide(&mut self,id:&str,child:Element)->Result<()>{
        surface(id)?;
        ensure!(child.slots.is_empty(),"Components cannot recursively mount slots. Use ui::native()");
        let mut count=0;
        child.node.walk(&mut |n|{if matches!(n,Node::Widget(Widget::Native)){count+=1;}});
        ensure!(count<=1,"Only one native instance per component");
        if id=="root"{ensure!(count==1,"The root wrapper must keep its workspace. Return your layout from layout()");}
        ensure!(self.components.insert(id.into(),Component{content:Some(child.node),source:String::new()}).is_none(),"Duplicate component provider {id}");
        Ok(())
    }
    pub(super) fn disable(&mut self,id:&str)->Result<()>{
        ensure!(surface(id)?.optional,"The workspace requires a root");
        ensure!(self.components.insert(id.into(),Component{content:None,source:String::new()}).is_none(),"Duplicate component provider {id}");
        Ok(())
    }
    pub(super) fn optional(&mut self,name:&str,fallback:Element)->Result<Element>{
        match name {
            "sidebar"|"chat"|"titlebar"|"tabs"|"editor"=>self.slot(name),
            _=>{ensure!(valid_text(name,64),"Invalid optional slot");self.fallbacks.push(name.to_owned()); Ok(fallback)}
        }
    }
    pub(super) fn named(&mut self,id:&str,name:&str,child:Element)->Result<Element>{
        self.unique(id)?;
        ensure!(valid_text(name,128),"Invalid accessible name");
        self.child(child,|child|Widget::Named{id:id.into(),name:name.into(),child})
    }
    pub(super) fn input(&mut self,id:&str,placeholder:&str)->Result<Element>{
        self.unique(id)?;
        ensure!(valid_text(placeholder,160),"Invalid input placeholder");
        self.element(Node::Widget(Widget::Input{id:id.into(),placeholder:placeholder.into()}),1,vec![])
    }
    pub(super) fn read(&mut self,key:&str)->Result<Element>{
        ensure!(selector(key),"Unknown selector {key:?}");
        self.element(Node::Widget(Widget::Read(key.into())),1,vec![])
    }
    pub(super) fn when(&mut self,key:&str,child:Element)->Result<Element>{
        ensure!(selector(key),"Unknown visibility selector {key:?}");
        self.child(child,|child|Widget::Visible{selector:key.into(),child})
    }
    pub(super) fn selected(&mut self,action:&str,child:Element)->Result<Element>{
        command(action)?;
        self.child(child,|child|Widget::Selected{action:action.into(),child})
    }
    pub(super) fn menu(&mut self,id:&str,title:&str,items:Element)->Result<Element>{
        self.unique(id)?;
        ensure!(valid_text(title,100),"Invalid menu title");
        self.child(items,|items|Widget::Menu{id:id.into(),title:title.into(),items})
    }
    pub(super) fn list(&mut self,id:&str,selector:&str,item:Element)->Result<Element>{
        self.unique(id)?;
        ensure!(matches!(selector,"sessions"|"projects"|"rows"|"tests"),"Unknown list selector {selector:?}");
        let mut invalid=false;
        item.node.walk(&mut |n|if let Node::Widget(w)=n {
            if w.id().is_some() || matches!(w,Widget::Native){invalid=true;}
        });
        ensure!(!invalid,"Lists cannot repeat a stateful or native widget");
        self.child(item,|item|Widget::List{id:id.into(),selector:selector.into(),item})
    }
    pub(super) fn stack(&mut self,id:&str,children:Vec<Element>)->Result<Element>{
        self.unique(id)?;
        ensure!(children.len()<=8 && children.iter().all(|c|c.slots.is_empty()),"Expected up to eight overlay elements");
        self.group(children,|items|Node::Column(items)).map(|mut group|{
            if let Node::Column(children)=group.node{group.node=Node::Widget(Widget::Stack{id:id.into(),children});}
            group
        })
    }
    pub(super) fn tabs(&mut self,id:&str,titles:Vec<String>,children:Vec<Element>)->Result<Element>{
        self.unique(id)?;
        ensure!(children.len()<=16 && children.len()==titles.len() && titles.iter().all(|s|valid_text(s,80))
            && children.iter().all(|p|p.slots.is_empty()),"Expected matching tab names and pages");
        self.group(children,Node::Column).map(|mut group|{
            if let Node::Column(pages)=group.node{group.node=Node::Widget(Widget::Tabs{id:id.into(),titles,pages});}
            group
        })
    }

    pub(super) fn panel(&mut self,id:&str,name:&str,icon:&str,query:&str,body:Element)->Result<Element>{
        self.unique(id)?;
        ensure!(valid_text(name,80) && package::id(icon) && (query.is_empty() || package::id(query)), "Invalid panel declaration");
        self.child(body,|body|Widget::Panel{id:id.into(),name:name.into(),icon:icon.into(),query:query.into(),body})
    }

    pub(super) fn submit(&mut self,label:&str,cmd:&str,args:Data)->Result<Element>{
        ensure!(valid_text(label,100) && package::id(cmd),"Invalid submit action");
        let fields=serde_json::from_value::<BTreeMap<String,String>>(args.0)?;
        ensure!(fields.len()<=24 && fields.iter().all(|(name,key)|package::id(name) &&
            ((selector(key) && (key.starts_with("input.") || key.starts_with("row."))) ||
                key.strip_prefix("literal.").is_some_and(|s|valid_text(s,128)))),
            "Submit arguments must be explicit inputs, result columns or literals");
        self.element(Node::Widget(Widget::Submit{label:label.into(),command:cmd.into(),fields}),1,vec![])
    }
}

pub(super) fn validate(layout:&Layout, panel:bool)->Result<()>{
    let mut ids=BTreeSet::new();
    let mut invalid=None;
    let mut inputs=BTreeSet::new();
    let mut submitted=BTreeSet::new();
    for (name,node) in std::iter::once(("layout",&layout.root))
        .chain(layout.components.iter().filter_map(|(id,c)|Some((id.as_str(),c.content.as_ref()?)))) {
        node.walk(&mut |n|if let Node::Widget(w)=n {
            if let Some(id)=w.id() && !ids.insert(id.to_owned()){
                invalid=Some(format!("Duplicate widget ID {id}"));
            }
            if name=="layout" && let Widget::Input{id,..}=w {inputs.insert(id.clone());}
            if let Widget::Submit{fields,..}=w {
                submitted.extend(fields.values().filter_map(|v|v.strip_prefix("input.").map(str::to_owned)));
            }
            if matches!(w,Widget::Native) && name=="layout" {invalid=Some("ui::native() belongs inside a component".into());}
            if matches!(w,Widget::Submit{..}|Widget::Panel{..}) && (!panel || name!="layout") {
                invalid=Some("A package panel is required for submit actions".into());
            }
            if matches!(w,Widget::Panel{..}) && !std::ptr::eq(n,&layout.root){invalid=Some("Nested package panels are not allowed".into());}
        });
    }
    if let Some(message)=invalid{bail!("{message}");}
    ensure!(submitted.is_subset(&inputs),"Submit refers to an unknown input");
    Ok(())
}

pub(crate) fn validate_fallbacks(m: &package::Manifest) -> Result<()> {
    if m.fallback.is_empty() {
        return Ok(());
    }
    ensure!(m.entry.ui.is_some() && !m.renderers.is_empty(),
        "Component fallbacks require a UI entry and explicit renderers");
    for (id, mode) in &m.fallback {
        let spec = surface(id)?;
        ensure!(spec.optional, "The trusted personal layout owns the root");
        ensure!(matches!(mode.as_str(), "native" | "hidden"), "Invalid fallback for {id}");
        let owner = spec.view().is_some_and(|view| m.views.iter().any(|v| v == view));
        ensure!(m.can("ui.replace") || (mode == "native" && owner && m.can("ui.views")),
            "Fallback for {id} requires ui.replace");
    }
    Ok(())
}

/// Renderer mismatch is known before running any code. An explicit
/// alternative is inert and cannot start editor callbacks, read UI state,
/// register commands or hide an undeclared component. Broken desktop code
/// still reports an error so the last valid generation can stay installed.
fn fallback_layout(release: &package::Release) -> Result<Layout> {
    let m = &release.manifest;
    validate_fallbacks(m)?;
    ensure!(!m.fallback.is_empty(), "This package has no desktop renderer or fallback");
    #[derive(serde::Deserialize)]
    struct Locations {
        fallback: BTreeMap<String, toml::Spanned<String>>,
    }
    let file = release.file("plugin.toml")?;
    let locations = toml::from_str::<Locations>(file)?.fallback;
    let mut components = BTreeMap::new();
    for (id, mode) in &m.fallback {
        let location = locations.get(id).context("Missing fallback declaration")?;
        let line = file[..location.span().start].lines().count().max(1);
        let source = format!("{} · plugin.toml:{line}", m.id);
        let content = (mode == "native").then_some(Node::Widget(Widget::Native));
        components.insert(id.clone(), Component { content, source });
    }
    Ok(Layout {
        root: Node::Spacer,
        components,
        fallbacks: m.fallback.keys().cloned().collect(),
        nav: Vec::new(),
        tools: Vec::new(),
        bindings: BTreeMap::new(),
        colors: BTreeMap::new(),
        labels: BTreeMap::new(),
        sizes: BTreeMap::new(),
    })
}

pub fn compile_package(release:&package::Release)->Result<Layout>{
    let m=&release.manifest;
    let file=m.entry.ui.as_deref().context("Missing UI entry")?;
    if !m.supports_renderer("desktop") {
        return fallback_layout(release);
    }
    let editor=m.entry.editor.as_ref().map(|_|crate::editor::Origin::new(release));
    let mut layout=evaluate_owned(release.file(file)?,&mut crate::Modules::default(),editor)?;
    let mut requested=BTreeSet::new();
    validate(&layout,true)?;
    ensure!(layout.nav.is_empty() && layout.tools.is_empty() && layout.bindings.is_empty() && layout.sizes.is_empty()
        && layout.colors.is_empty() && layout.labels.is_empty(),"A package cannot override personal preferences");
    for (name,component) in &layout.components {
        let own_native = m.can("ui.views") && surface(name)?.view().is_some_and(|id|m.views.iter().any(|v|v==id))
            && matches!(component.content,Some(Node::Widget(Widget::Native)));
        ensure!(own_native || m.can("ui.replace"),"Replacing components requires ui.replace");
    }
    ensure!(!layout.components.contains_key("root"),"The trusted personal layout owns the root");
    match &layout.root {
        Node::Widget(Widget::Panel{id,query,..})=>{
            ensure!(m.can("ui.views") && m.views.contains(id),"The panel must be declared in views with ui.views");
            if let Some(spec)=view_surface(id) {
                ensure!(spec.page(),"A package panel cannot replace a docked tool or dialog");
                ensure!(m.can("ui.replace"),"Replacing an existing page requires ui.replace");
                ensure!(!layout.components.contains_key(spec.id),"A page can have only one provider");
            }
            ensure!(query.is_empty() || m.can("commands.publish"),"Query requires a published command");
        }
        Node::Spacer if !layout.components.is_empty()=>(),
        _=>bail!("Return a ui::panel or a ui::spacer with component providers"),
    }
    let mut denied=false;
    let can_read=|key:&str|match key {
        "rows"|"empty"=>true,
        "usage"=>m.can("usage.read"),
        "editor.path"=>m.can("editor.read"),
        key if key.starts_with("browser.")=>m.can("browser.open"),
        "draft"=>false,
        _ if key.starts_with("row.") || key.starts_with("input.")=>true,
        _=>m.can("sessions.read")
    };
    for node in std::iter::once(&layout.root).chain(layout.components.values().filter_map(|c|c.content.as_ref())) {
        node.walk(&mut |n|{
            match n {
                Node::Widget(Widget::Submit{..}) if !m.can("commands.publish")=>denied=true,
                Node::Widget(Widget::Read(key)|Widget::Markdown(key)|Widget::List{selector:key,..}|Widget::Visible{selector:key,..})
                    if !can_read(key)=>denied=true,
                Node::Value(_)|Node::StatusItem{..} if !m.can("sessions.read")=>denied=true,
                Node::Button{action:Action::PackageEditor{command,origin},..}=>{
                    if !m.can("editor.read") || !origin.owns(command) {denied=true;}
                    requested.insert(command.clone());
                }
                Node::Button{action,..} if !matches!(action,Action::Plugins|Action::FocusInput|Action::ScrollToEnd|Action::ToggleSidebar|
                    Action::Workspace(_))=>denied=true,
                Node::Button{action:Action::Workspace(id),..} if id=="browser" || id.starts_with("browser.")=>{
                    if !m.can("browser.open"){denied=true;}
                }
                Node::Button{action:Action::Workspace(id),..} if !matches!(crate::commands::target(id),"search"|"settings"|"chat"|"focus_chat"|"focus_editor"|"zoom"|"usage"|"plugins"|"threads")=>denied=true,
                _=>{}
            }
        });
    }
    ensure!(!denied,"UI action or selector is outside the package grants");
    if !requested.is_empty() {
        let entry=m.entry.editor.as_deref().context("Missing editor entry")?;
        let published=crate::editor::Script::declared_commands(release.file(entry)?)?;
        ensure!(requested.is_subset(&published),"Editor buttons may only run commands registered by this package");
    }
    for c in layout.components.values_mut() {
        let line=c.source.rsplit_once(':').and_then(|(_,line)|line.parse::<usize>().ok()).unwrap_or(1);
        c.source=format!("{} · {file}:{line}",m.id);
    }
    Ok(layout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use package::Snapshot;
    #[test]
    fn renderer_fallbacks_are_inert_and_permission_checked() -> Result<()> {
        let manifest = r#"api = 1
id = "desk"
name = "Alternate renderer"
version = "1.0.0"
grants = ["ui.views"]
views = ["tasks"]
renderers = ["tablet"]
[entry]
ui = "tablet.rn"
[fallback]
"view.tasks" = "native"
"#;
        let compile = |manifest: &str| -> Result<Layout> {
            let release = Snapshot::bundled("desk", &[
                ("plugin.toml", manifest), ("tablet.rn", "this cannot be parsed"),
            ])?.release()?;
            compile_package(&release)
        };
        let layout = compile(manifest)?;
        assert_eq!(layout.fallbacks, ["view.tasks"]);
        let component = &layout.components["view.tasks"];
        assert_eq!(component.content, Some(Node::Widget(Widget::Native)));
        assert_eq!(component.source, "desk · plugin.toml:11");
        let replacement = manifest.replace("\"ui.views\"", "\"ui.views\", \"ui.replace\"");
        let hidden = compile(&replacement.replace("native", "hidden"))?;
        assert!(hidden.components["view.tasks"].content.is_none());
        for invalid in [
            manifest.replace("[\"tablet\"]", "[\"desktop\"]"),
            manifest.replace("native", "hidden"),
            manifest.replace("native", "other"),
            manifest.replace("view.tasks", "sidebar"),
            replacement.replace("view.tasks", "root"),
            replacement.replace("view.tasks", "missing"),
            manifest.replace("renderers = [\"tablet\"]", "renderers = []"),
            manifest.replace("[\"tablet\"]", "[\"tablet\", \"tablet\"]"),
            manifest.replace("[\"tasks\"]", "[\"tasks\", \"tasks\"]"),
            manifest.split("[fallback]").next().unwrap().to_string(),
        ] {
            assert!(compile(&invalid).is_err(), "{invalid}");
        }
        Ok(())
    }

    #[test]
    fn component_slots_are_unique_scoped_and_explain_fallbacks()->Result<()>{
        let code=r#"pub fn layout() {
            ui::provide("message",ui::column([ui::read("message.role"),ui::native()]));
            ui::disable("inspector");
            ui::row([ui::optional("graph",ui::text("No graph")),ui::slot("chat")])
        }"#;
        let view=compile(code)?;
        assert_eq!(view.fallbacks,["graph"]);
        assert_eq!(view.components["message"].source,"ui.rn:2");
        assert!(view.components["inspector"].content.is_none());
        for body in [
            r#"ui::provide("message",ui::slot("chat"));"#,
            r#"ui::provide("message",ui::row([ui::native(),ui::native()]));"#,
            r#"ui::disable("root");"#,
            r#"ui::disable("chat"); ui::disable("chat");"#,
            r#"ui::input("filter","Filter"); ui::list("filter","sessions",ui::text("X"));"#,
            r#"ui::list("all","rows",ui::input("item","Title"));"#,
            r#"ui::list("all","credentials",ui::text("x"));"#,
            r#"ui::read("auth.token");"#,
        ]{
            let s=format!("pub fn layout(){{{body} ui::slot(\"chat\")}}");
            assert!(compile(&s).is_err(),"unexpectedly accepted {body}");
        }
        Ok(())
    }
    #[test]
    fn editor_buttons_are_bound_to_their_declaring_package_and_release()->Result<()>{
        let compile=|package:&str,id:&str,button:&str,entry:bool|->Result<Layout>{
            let metadata=if entry {r#"editor="editor.rn""#} else {""};
            let manifest=format!(r#"api=1
id="{package}"
name="Editor"
version="1.0.0"
grants=["ui.replace","editor.read","editor.write"]
[entry]
ui="ui.rn"
{metadata}
"#);
            let source=format!(r#"pub fn setup(){{editor::command("{id}","Safe",action);}}
            pub fn action(ctx){{editor::edit([(0,0,"safe")])}}"#);
            let ui=format!(r#"pub fn layout(){{
                ui::provide("editor",ui::column([
                    ui::native(),ui::button("Safe","editor.command.{button}")
                ]));
                ui::spacer()
            }}"#);
            let mut files=vec![("plugin.toml",manifest.as_str()),("ui.rn",ui.as_str())];
            if entry {files.push(("editor.rn",source.as_str()));}
            let release=Snapshot::bundled(package,&files)?.release()?;
            compile_package(&release)
        };
        let approved=compile("team.sql","team.sql.mark","team.sql.mark",true)?;
        let mut linked=false;
        approved.components["editor"].content.as_ref().unwrap().walk(&mut |n|{
            if let Node::Button{action:Action::PackageEditor{command,origin},..}=n{
                linked=command=="team.sql.mark" && origin.owns(command);
            }
        });
        assert!(linked);
        for (package,command,button,entry) in [
            ("team","team.sql.mark","team.sql.mark",true),
            ("team.sql","team.mark","team.mark",true),
            ("team.sql","team.sql.ok","team.sql.absent",true),
            ("team.sql","team.sql.ok","team.sql.other.mark",true),
            ("team.sql","team.sql.ok","team.sql.ok",false),
            ("team.sql","team.sql.mark","sql.run",true),
            ("team","team.sql","team.sql",false),
        ] {
            assert!(compile(package,command,button,entry).is_err(),"unexpected access for {package} to {button}");
        }
        Ok(())
    }

    #[test]
    fn browser_toolbar_uses_public_commands_and_narrow_state_grants()->Result<()>{
        let entry=include_str!("../../../../examples/rune/extensions/browser-tools/ui.rn");
        let manifest=include_str!("../../../../examples/rune/extensions/browser-tools/plugin.toml");
        let load=|manifest:&str,script:&str|->Result<Layout>{
            let snapshot=Snapshot::bundled("other-browser-tools",&[
                ("plugin.toml",&manifest.replace("browser-tools","other-browser-tools")),
                ("ui.rn",script)
            ])?;
            compile_package(&snapshot.release()?)
        };
        let layout=load(manifest,entry)?;
        assert_eq!(layout.components.len(),2);
        assert!(layout.components.contains_key("browser.toolbar"));
        assert!(layout.components.contains_key("browser.status"));
        for grant in ["ui.replace","browser.open"]{
            assert!(load(&manifest.replace(grant,"editor.read"),entry).is_err());
        }
        for selector in ["browser.url","browser.page","browser.cookies","browser.screenshot"]{
            assert!(load(manifest,&entry.replace("browser.zoom\"", &format!("{selector}\""))).is_err());
        }
        Ok(())
    }

    #[test]
    fn planner_uses_the_same_package_renderer_as_a_local_copy()->Result<()>{
        let entry=include_str!("../../../../examples/rune/extensions/cycle-planner/ui.rn");
        let manifest=include_str!("../../../../examples/rune/extensions/cycle-planner/plugin.toml");
        let layout=|script:&str|->Result<Layout>{
            let snapshot=Snapshot::bundled("my-planner",&[
                ("plugin.toml",&manifest.replace("cycle-planner","my-planner")),
                ("ui.rn",script),("actions.rn",""),("migrations/001.sql","")
            ])?;
            compile_package(&snapshot.release()?)
        };
        let view=layout(entry)?;
        assert!(view.root.selectors().contains("rows"));
        for code in [
            entry.replace("row.1","auth.token"),
            entry.replace("input.title","input.absent"),
            entry.replace("input.title","draft"),
            entry.replace("input.title","session"),
            entry.replace("ui::text(\"Cards\")","ui::markdown(\"message.text\")"),
            entry.replace("ui::text(\"Cards\")","ui::style(\"mystery\",ui::text(\"Cards\"))"),
            entry.replace("row.1","thread"),
            entry.replace("row.1","row.200"),
            entry.replace("ui::style(\"heading\",ui::text(\"Cards\"))","ui::button(\"Start\", \"test.first\")"),
            entry.replace("ui::panel(","ui::disable(\"composer\"); ui::panel("),
        ] {assert!(layout(&code).is_err(),"{code}");}
        Ok(())
    }
}
