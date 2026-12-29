//! Window-local, resolved command table. Only explicit user gestures dispatch
//! actions. A remote host may advertise commands but never supply shortcuts.
mod modes;
mod navigation;
pub(crate) use navigation::{Motion, Selection, navigation_area, reset_navigation};
mod invoke;
pub use modes::{capture,feedback,preview,tick};
pub use invoke::dispatch;

use super::*;
use rune_ui::{Chord, ChordMod, KeyPlatform};
use saturn_base::protocol::KeyConfig;
use saturn_rune::{Status,commands::{canonical, ACTIONS},options::{Mapping, resolve}};
use std::collections::{BTreeMap,BTreeSet};

#[derive(Default)]
pub struct Registry {
    pub status: Status,
    pub bindings: Vec<Binding>,
    pub conflicts: Vec<String>,
    pub explanations: BTreeMap<String,String>,
    pub config: Option<KeyConfig>,
    pub trusted: bool,
    pub enhanced: bool,
    pub checking: Option<String>,
    layout: Vec<Binding>,
    connected: bool,
    generation: u64,
    keys_revision: u64,
    leader: Option<Binding>,
    pub sequences:Vec<Mapping>,
    pub(super) mode:Option<modes::Mode>,
    pub(crate) navigation: navigation::Navigation,
    pub(crate) normal_keys: bool,
    plain_leader: bool,
    overrides: BTreeSet<String>,
    pub(crate) default_sidebar: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    keys: Chord,
    pub hint: String,
    pub action: String,
    pub source: String,
    pub scope: String,
}

impl Binding {
    pub fn conflicts(&self, other: &Self) -> bool {
        self.scope == other.scope && self.keys.same_keys(&other.keys, KeyPlatform::current())
    }

    pub fn parse(hint: &str, action: &str) -> anyhow::Result<Self> {
        let keys = Chord::parse(&hint.to_ascii_lowercase())
            .map_err(|e| anyhow::anyhow!("Invalid shortcut {hint:?} · {e}"))?;
        anyhow::ensure!(
            [ChordMod::Ctrl,ChordMod::Primary,ChordMod::Alt,ChordMod::Super,ChordMod::Hyper]
            .into_iter().any(|m| keys.has(m)) || hint.to_ascii_lowercase().strip_prefix('f').and_then(|f| f.parse::<u8>().ok()).is_some_and(|n|(1..=12).contains(&n)),
            "A global shortcut like {hint:?} needs a modifier other than Shift"
        );
        Ok(Self {
            keys,
            hint: hint.into(),
            action: canonical(action).into(),
            source: "ui.rn".into(),
            scope:"workspace".into(),
        })
    }

    pub fn origin(mut self,source:&str) -> Self {
        self.source=source.into();
        self
    }
}

fn local_primary() -> bool {
    match std::env::var("SATURN_URL") {
        Err(std::env::VarError::NotPresent)=>true,
        Ok(url)=>url::Url::parse(&url).ok().and_then(|u|u.host().map(|h|match h {
            url::Host::Ipv4(ip)=>ip.is_loopback(),
            url::Host::Ipv6(ip)=>ip.is_loopback(),
            url::Host::Domain(host)=>host=="localhost",
        })).unwrap_or(false),
        _=>false,
    }
}

fn pane(tx:&Tx) -> &'static str {
    if editor::code_focused(tx) {return "editor";}
    match tx.focused().unwrap_or("") {
        k if k.starts_with("terminal-grid")=>"terminal",
        k if k.starts_with("editor-")=>"editor",
        k if k.starts_with("rail-")=>"sidebar",
        k if k.starts_with("chat-") || k.starts_with("composer") => "chat",
        _=>"workspace",
    }
}

impl Registry {
    pub fn new(bindings: Vec<Binding>) -> Self {
        let mut registry=Self{ trusted:local_primary(), ..Self::default()};
        registry.set_layout(bindings);
        registry
    }

    pub fn set_layout(&mut self,bindings:Vec<Binding>){
        self.layout=bindings;
        self.resolve();
    }

    pub fn hint(&self, action: &str) -> &str {
        let id=canonical(action);
        self.bindings.iter().find(|b| b.action == id)
            .map(|b| b.hint.as_str()).or_else(||self.sequences.iter().find(|m|m.id==id).map(|m|m.keys.as_str())).unwrap_or("")
    }

    pub fn disconnect(&mut self) {
        self.connected = false;
        self.status = Status::default();
        self.generation = self.generation.wrapping_add(1);
        self.keys_revision=self.keys_revision.wrapping_add(1);
        self.resolve();
    }

    pub fn binding(&self,event:&KeyEvent,tx:&Tx)->Option<&str>{
        let scope=pane(tx);
        self.bindings.iter()
            .filter(|b|(b.scope==scope || b.scope=="workspace") && b.keys.matches_tx(event,tx))
            .find(|b| match b.action.as_str() {
                id if saturn_rune::editor::action_id(id).is_some() => editor::code_focused(tx),
                id if id.starts_with("thread.jump.")=>!matches!(scope,"terminal"|"editor"),
                "windows.quick" => !tx.text_focused() && tx.text_selection().is_none() && !matches!(scope,"terminal"|"editor"),
                "prefix" => !tx.text_focused() && tx.text_selection().is_none() && !matches!(scope,"terminal"|"editor"),
                "chat.find" => scope=="chat" || (scope=="workspace" && !tx.text_focused()),
                "find.file" => scope != "terminal",
                "terminal.copy"|"terminal.paste" => scope=="terminal",
                _=>true,
            }).map(|b|b.action.as_str())
    }

    fn resolve(&mut self) {
        self.mode=None;
        self.bindings.clear();
        self.sequences.clear();
        self.leader=None;
        self.navigation = Default::default();
        self.normal_keys = !self.trusted || resolve(&self.status.options, "keys.navigation", "", "")
            .is_none_or(|opt| opt.value != false);
        self.conflicts.clear();
        self.explanations.clear();
        let mut options = Vec::new();
        let mut occupied = BTreeSet::new();
        let mut add=|id:&str,keys:&str,source:&str,scope:&str| {
            let id=canonical(id).to_owned();
            let slot=(scope.to_owned(),id.clone());
            if !occupied.insert(slot) {
                if !keys.is_empty() {
                    let line=self.explanations.entry(id).or_default();
                    if !line.is_empty(){line.push_str(" · ");}
                    line.push_str(&format!("Overrides {keys} from {source}"));
                }
                return;
            }
            if keys.is_empty() {
                self.explanations.insert(id,format!("Unbound in {source}"));
                return;
            }
            options.push(Mapping{keys:keys.to_owned(),id,source:source.into(),scope:scope.into()});
        };
        if let Some(keys)=&self.config {
            if let Some(error)=&keys.error {self.conflicts.push(error.clone());}
            for (id,key) in &keys.bindings {add(id,key,"keys.toml","workspace");}
            for (index,custom) in keys.custom.iter().enumerate() {
                add(&format!("custom:{index}"),&custom.keys,"keys.toml","workspace");
            }
        }
        let bundled=|b:&&Binding|b.source.starts_with("Bundled");
        for b in self.layout.iter().filter(|b|!bundled(b)) {
            add(&b.action,&b.hint,&b.source,&b.scope);
        }
        if self.trusted {
            for mapping in &self.status.mappings {add(&mapping.id,&mapping.keys,&mapping.source,&mapping.scope);}
            for c in &self.status.commands {
                if let Some(k)=&c.keys && !self.status.mappings.iter().any(|m|m.id==c.id && m.scope=="workspace") {
                    add(&c.id,k,"init.rn","workspace");
                }
            }
        }
        let explicit=occupied.clone();
        self.overrides = explicit.iter().filter(|(scope,_)| scope=="workspace").map(|(_,id)| id.clone()).collect();
        let mut preset=Vec::new();
        for b in self.layout.iter().filter(bundled) {
            if !explicit.contains(&(b.scope.clone(),b.action.clone())) {
                preset.push(Mapping{keys:b.hint.clone(),id:b.action.clone(),scope:b.scope.clone(),source:b.source.clone()});
            }
        }
        for action in ACTIONS.iter().filter(|a| !a.keys.is_empty()) {
            if !explicit.contains(&("workspace".to_string(),action.id.to_string())) {
                preset.push(Mapping{keys:action.keys.into(),id:action.id.into(),source:"Standard".into(),scope:"workspace".into()});
            }
        }
        // Put recovery and tab access ahead of all script bindings.
        self.bindings.push(Binding::parse("mod+shift+r","reload").unwrap().origin("Recovery"));
        for i in 1..=9 {
            self.bindings.push(Binding::parse(&format!("Alt+{i}"),&format!("tab:{i}")).unwrap().origin("Reserved"));
        }
        let leader=resolve(&self.status.options,"keys.leader","","").filter(|_|self.trusted);
        self.plain_leader = leader.is_none_or(|opt| opt.value.as_str().is_some_and(|k| k.eq_ignore_ascii_case("space")));
        if !self.plain_leader && let Some(opt)=leader && let Some(key)=opt.value.as_str() {
            options.push(Mapping{keys:key.into(),id:"leader".into(),scope:"workspace".into(),source:opt.source.clone()});
        }
        for item in options.into_iter().chain(preset) {
            if item.keys.starts_with("<leader>") {
                if let Some(owner)=self.sequences.iter().find(|b|b.scope==item.scope && (b.keys.starts_with(&item.keys)||item.keys.starts_with(&b.keys))) {
                    self.conflicts.push(format!("{} · {} conflicts with {} in {}",item.source,item.keys,owner.id,owner.source));
                }else{self.sequences.push(item);}
                continue;
            }
            let mut b=match Binding::parse(&item.keys,&item.id) {
                Ok(b)=>b.origin(&item.source),
                Err(e)=>{self.conflicts.push(format!("{} · {e}",item.source));continue;}
            };
            b.scope=item.scope;
            if let Some(owner)=self.bindings.iter().find(|a|a.conflicts(&b) || matches!(a.source.as_str(),"Reserved"|"Recovery") && a.keys.same_keys(&b.keys,KeyPlatform::current())) {
                if owner.action!=b.action {
                    self.conflicts.push(format!("{} · {} from {} conflicts with {} in {}",b.hint,b.action,b.source,owner.action,owner.source));
                }
                continue;
            }
            if b.action=="leader" {self.leader=Some(b.clone());}
            self.bindings.push(b);
        }
        self.bindings.sort_by_key(|b|b.scope=="workspace");
        if !self.plain_leader && self.leader.is_none()&&!self.sequences.is_empty(){
            self.conflicts.push("Leader sequences require an available keys.leader binding".into());
            self.sequences.clear();
        }
    }
}

pub fn connect(s:&mut State, hello:&Value){
    s.commands.disconnect();
    s.commands.connected=hello["rune"]==1;
    s.commands.enhanced=hello["capabilities"]["rune.actions"]==1;
    if s.commands.trusted && hello["capabilities"]["keys"]==1 {
        let rev=s.commands.keys_revision;
        s.request("","keys.get",json!({}),move|s,result,_|{
            if s.commands.keys_revision==rev && let Ok(v)=result { keys(s,v); }
        });
    }
    refresh(s,false);
}

pub fn keys(s:&mut State, data:Value){
    if s.commands.trusted && let Ok(config)=serde_json::from_value::<KeyConfig>(data) {
        s.commands.keys_revision=s.commands.keys_revision.wrapping_add(1);
        s.commands.config=Some(config);
        s.commands.resolve();
    }
}

pub fn refresh(s:&mut State,reload:bool) {
    if !s.commands.connected {
        if reload { s.error=Some("Personal Rune commands are disabled on this daemon.".into()); }
        return;
    }
    s.commands.generation=s.commands.generation.wrapping_add(1);
    let revision=s.commands.generation;
    s.request("",if reload{"rune.reload"}else{"rune.status"},json!({}),move|s,result,_|{
        if revision!=s.commands.generation{return;}
        match result.and_then(|v|serde_json::from_value::<Status>(v).map_err(|e|e.to_string())) {
            Ok(status)=>{
                let changed=status.revision!=s.commands.status.revision || status.enabled!=s.commands.status.enabled;
                s.commands.status=status;
                if changed {
                    s.commands.resolve();
                    settings::reapply(s);
                }
                if reload {
                    if let Some(error)=s.commands.status.error.clone(){s.error=Some(error);}
                    else {s.notice=Some(format!("Rune loaded · revision {}",s.commands.status.revision));}
                }
            }
            Err(e)=>s.error=Some(e),
        }
    });
}

pub fn apply_options(s:&mut State) {
    let opts=&s.commands.status.options;
    let sid=s.active.as_deref().filter(|id|s.machine(id).is_empty()).unwrap_or("");
    let option=|name,pane|resolve(opts,name,sid,pane).filter(|_|s.commands.trusted).map(|o|&o.value);
    let number=|name,pane,base|option(name,pane).and_then(|v|v.as_f64()).map_or(base,|v|v as f32);
    let side=option("workspace.sidebar","").and_then(Value::as_bool);
    let chat=number("chat.font","chat",s.theme.chat_font);
    let code=number("editor.font","editor",s.theme.code_font);
    let rail=number("sidebar.font","sidebar",s.theme.sidebar_font);
    let width=number("chat.width","chat",s.theme.message_width);
    let split=number("workspace.split","",s.theme.split);
    s.theme.chat_font=chat;
    s.theme.code_font=code;
    s.theme.sidebar_font=rail;
    s.theme.message_width=width;
    s.theme.split=split;
    if side!=s.commands.default_sidebar {s.ui.hide_sidebar = !side.unwrap_or(true);s.commands.default_sidebar=side;}
}

pub fn available(s:&State)->bool {
    s.commands.connected && s.commands.status.enabled && s.active().is_some_and(|x|s.machine(&x.id).is_empty())
}

pub fn run(s:&mut State,action:&str,tx:&mut Tx){
    if !available(s){
        s.error=Some("Choose a local thread with Rune enabled on saturnd.".into());
        return;
    }
    let status=&s.commands.status;
    if !status.commands.iter().any(|cmd|cmd.id==action) && action!="test.first" {
        s.error=Some(format!("No active Rune command named {action}"));
        return;
    }
    let session=s.active.clone();
    let mut params=json!({"id":action,"revision":status.revision,"sessionId":session});
    if s.commands.enhanced{params["desktop"]=json!(true);}
    s.request("","rune.run",params,move|s,reply,tx|match reply{
        Ok(v)=>{
            if session==s.active && v["open"]=="test.results"{s.dispatch("test.results",tx);}
            s.notice=Some(v["message"].as_str().map(str::to_owned).unwrap_or_else(||format!("Running {}",v["name"].as_str().unwrap_or("test"))));
        }
        Err(error)=>{s.error=Some(error);refresh(s,false);}
    });
    tx.request_poll();
}

pub fn catalog(s:&State)->Vec<(&'static str,String,String)>{
    let mut list=Vec::new();
    let mut seen=BTreeSet::new();
    let mut add=|category:&'static str,title:&str,id:&str|{
        let action=saturn_rune::commands::target(id);
        if !editor::enabled(s,action) {return;}
        if action.starts_with("design.") && !crate::design::offered(s,action) {return;}
        if matches!(action,"recording.keep"|"recording.mark"|"recording.draw") && !s.media.is_recording() {return;}
        if action=="recording.draw" && !cfg!(target_os="linux") {return;}
        if (action.starts_with("task.") || matches!(action, "find.tasks"|"find.docs")) && !pages::native_tasks(s) { return; }
        if saturn_rune::ui::view_surface(action).is_some_and(|spec|spec.page()) && !pages::available(s,action){return;}
        let title=s.desktop.page_panel(action).map_or(title,|(name,_)|name);
        if action=="browser" || action.starts_with("browser.") {
            if !browser::offers(s,action) || !seen.insert(canonical(id).to_string()){return;}
            list.push((category,title.to_owned(),canonical(id).to_string()));
        } else if settings::packages::visible(s,action) && seen.insert(canonical(id).to_string()) {
            list.push((category,title.to_owned(),canonical(id).to_string()));
        }
    };
    if available(s) {
        for cmd in &s.commands.status.commands {add("Rune",&cmd.label,&cmd.id);}
    }
    for id in s.commands.bindings.iter().map(|b| &b.action).chain(s.commands.sequences.iter().map(|m| &m.id)) {
        if let Some(key)=saturn_rune::commands::focus_key(id) {
            add("Controls",&format!("Focus {key}"),id);
        }
    }
    for (action,label) in editor::catalog(s) {add("Editor",label,&action);}
    for (id,name) in settings::profiles::options(s){add("Desktop profile",&name,&format!("desktop-profile:{id}"));}
    for (id,name,_) in s.desktop.panels(){add("Panels",name,&format!("panel:{id}"));}
    for (title,action) in settings::packages::commands(s){add("Packages",&title,&action);}
    for (_,title,id) in s.nav.iter().chain(&s.tools){add("Actions",title,id);}
    if let Some(keys)=&s.commands.config {
        for (i,c) in keys.custom.iter().enumerate(){add("Custom",&c.label,&format!("custom:{i}"));}
    }
    for a in ACTIONS {add(a.group,a.label,a.id);}
    list
}

#[cfg(test)]
mod tests{
    use super::*;
    use saturn_rune::options::OptionValue;

    fn records()->Registry{
        let mut r=Registry::new(Scene::bundled().bindings);
        r.trusted=true;
        r.status.mappings=vec![
            Mapping{keys:"Alt+Shift+R".into(),id:"test.first".into(),source:"rune/keys.rn:3".into(),scope:"workspace".into()},
            Mapping{keys:"Ctrl+Shift+R".into(),id:"view.board".into(),source:"init.rn:4".into(),scope:"workspace".into()},
        ];
        r.resolve();
        r
    }

    #[test]
    fn registry_preserves_choices_reports_conflicts_and_honors_unbinding(){
        let mut r=records();
        assert_eq!(r.hint("test.first"),"Alt+Shift+R");
        assert_eq!(r.hint("tasks"),"");
        assert!(r.conflicts.iter().any(|e|e.contains("Recovery") && e.contains("init.rn:4")));
        r.config=Some(KeyConfig{path:"keys.toml".into(),error:None,custom:vec![],bindings:BTreeMap::from([
            ("test.first".into(),"".into()),("view.board".into(),"Alt+T".into()),
            ("composer".into(),"".into()),("palette".into(),"Ctrl+F".into()),
        ])});
        r.resolve();
        assert_eq!(r.hint("test.first"),"");
        assert_eq!(r.hint("new_thread"),"");
        assert_eq!(r.hint("tasks"),"Alt+T");
        assert_eq!(r.hint("search"),"Ctrl+F");
        assert!(r.explanations["test.first"].contains("Unbound in keys.toml"));
        assert!(!r.bindings.iter().any(|b|b.hint=="Ctrl+Shift+N"));
        r.disconnect();
        assert_eq!(r.hint("test.first"),"");
        assert_eq!(r.hint("search"),"Ctrl+F");
    }

    #[test]
    fn a_remote_primary_can_never_claim_shortcuts_or_set_a_leader(){
        let mut r=records();
        r.trusted=false;
        r.status.options.push(OptionValue{name:"keys.leader".into(),value:json!("Alt+F"),source:"init.rn:1".into(),scope:"user".into()});
        r.resolve();
        assert_eq!(r.hint("test.first"),"Ctrl+Shift+T");
        assert_eq!(r.hint("leader"),"");
        assert!(r.conflicts.is_empty(),"{:?}",r.conflicts);
        for action in ACTIONS.iter().filter(|a|!a.keys.is_empty()) {
            assert!(r.bindings.iter().any(|b|b.action==action.id),"{}",action.id);
        }
    }

    #[test]
    fn leader_collisions_are_explained_even_when_a_sequence_is_a_prefix(){
        let mut r=Registry::new(vec![]);
        r.trusted=true;
        r.status.options.push(OptionValue{name:"keys.leader".into(),value:json!("Ctrl+Space"),source:"init.rn:1".into(),scope:"user".into()});
        for (id,seq) in [("test.first","t"),("view.forge","tr")]{
            r.status.mappings.push(Mapping{keys:format!("<leader>{seq}"),id:id.into(),source:"init.rn".into(),scope:"workspace".into()});
        }
        r.resolve();
        assert_eq!(r.sequences.len(),1);
        assert!(r.conflicts.iter().any(|e|e.contains("test.first")),"{:?}",r.conflicts);
    }
}
