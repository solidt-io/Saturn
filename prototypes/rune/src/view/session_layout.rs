use super::*;


impl State{
    pub(crate) fn reading_position(&self,key:&str)->Option<&book::Position>{
        self.ui.book.position(key)
    }
    pub(crate) fn remember_position(&mut self,key:String,offset:Option<f32>,anchor:Option<(String,f32)>){
        self.ui.book.save_position((key,offset.map(|offset|book::Position{offset,anchor})));
    }
}

pub(crate) struct ProfileBook(book::Book);
impl ProfileBook{
    pub(crate) fn load(options:&Options)->anyhow::Result<Self>{
        if !options.live || options.bundled{return Ok(Self(book::Book::default()));}
        let profile=options.profile.as_ref().map(|name|format!("profile:{name}"))
            .or_else(||options.path.clone().or_else(||std::env::var_os("SATURN_RUNE_DIR").map(PathBuf::from))
                .map(|p|format!("custom:{}",p.display())))
            .unwrap_or_else(||"personal".into());
        Ok(Self(book::Book::open(&paths::paths().state,&profile,options.window.as_deref())?))
    }
    pub(crate) fn enter(self,s:&mut State,tx:&mut Tx){
        record(s);
        let last=s.active.clone();
        s.ui.book=self.0;
        s.ui.recent=recent::Recent::default();
        drafts::reset_profile(s);
        s.sidebar.restore(std::mem::take(&mut s.ui.book.rail));
        s.active=s.ui.root_session.clone().or(last.clone());
        restore(s,false);
        if last!=s.active{s.reopen(tx);}
        else{crate::chat::restore_position(s,tx);restore_connections(s,tx);}
    }
}

pub(crate) fn configure_window(s:&mut State,options:&Options){
    match ProfileBook::load(options){
        Ok(store)=>{s.ui.book=store.0;s.sidebar.restore(std::mem::take(&mut s.ui.book.rail));}
        Err(e)=>s.notice=Some(format!("Workspace settings are read-only · {e:#}")),
    }
    reset(s,false);
}

fn defaults(root:&Node,ratio:f32,editor_active:bool)->book::Preferences{
    fn pair(root:&Node)->Option<(bool,bool)>{
        if let Node::Row(nodes)|Node::Column(nodes)=root && nodes.len()==2 &&
            nodes[0].has_slot(Slot::Chat)!=nodes[0].has_slot(Slot::Editor) &&
            nodes[0].has_slot(Slot::Chat)==nodes[1].has_slot(Slot::Editor) &&
            nodes[0].has_slot(Slot::Editor)==nodes[1].has_slot(Slot::Chat) {
            return Some((matches!(root,Node::Column(_)),nodes[0].has_slot(Slot::Editor)));
        }
        root.children().iter().find_map(pair)
    }
    let (rows,editor_first)=pair(root).unwrap_or_default();
    book::Preferences::fresh(ratio,editor_active,rows,editor_first)
}

pub(crate) fn reset(s:&mut State,editor_active:bool){
    let mut prefs=defaults(&s.root,s.theme.split,editor_active);
    prefs.hidden=!s.commands.default_sidebar.unwrap_or(true);
    assign(s,prefs);
}

fn assign(s:&mut State,mut prefs:book::Preferences){
    if !prefs.adjusted{
        let defaults=defaults(&s.root,s.theme.split,prefs.panes.active==EDITOR);
        let zoom=prefs.panes.zoom;
        prefs.panes=defaults.panes;
        prefs.panes.zoom=zoom;
    }
    s.ui.panes=prefs.panes;
    s.ui.rail=prefs.rail;
    s.ui.adjusted=prefs.adjusted;
    s.ui.hide_sidebar=prefs.hidden;
    s.ui.shell=None;
    s.ui.pending_split=None;
}

pub(crate) fn update_layout(s:&mut State,scene:&Scene) {
    if !s.ui.adjusted{
        let zoom=s.ui.panes.zoom;
        s.ui.panes=defaults(&scene.root,scene.theme.split,s.ui.panes.active==EDITOR).panes;
        s.ui.panes.zoom=zoom;
    }
}

pub(crate) fn record(s:&mut State){
    drafts::capture(s);
    if let Some(prefs)=s.sidebar.changed(){s.ui.book.save_rail(prefs);}
    if s.active.is_none(){
        if let Some(e)=s.ui.book.error(){s.notice=Some(e);}
        return;
    }
    let ui=&mut s.ui;
    if let Some(e)=ui.book.record(book::Preferences{
        panes:ui.panes.clone(),adjusted:ui.adjusted,rail:ui.rail,hidden:ui.hide_sidebar,
    }){s.notice=Some(e);}
}

pub(crate) fn restore(s:&mut State,first:bool){
    s.ui.root_session=s.active.clone();
    let machine=s.active.as_ref().map(|id|s.machine(id).to_owned()).unwrap_or_default();
    match s.ui.book.enter(&machine,s.active.as_deref()){
        Some(prefs)=>assign(s,prefs),
        None=>reset(s,first),
    }
    if let Some(root)=s.ui.root_session.clone(){
        let panes=visible(s);
        for id in panes.panes.iter().filter(|id|!matches!(id.as_str(),MAIN|EDITOR)){
            if s.chat_pane(id){
                s.ui.parents.entry(id.clone()).or_insert_with(||root.clone());
                if *id==panes.active{s.active=Some(id.clone());}
            }
        }
    }
}

/// A stale or foreign session is never a license to attach, even if its ID
/// is in an old JSON file. Do not mount another project's shell or chat.
pub(super) fn compatible(s:&State,id:&str)->bool{
    let Some(root)=s.workspace_session()else{return false;};
    id!=root.id && !root.archived && s.machine(id)==s.machine(&root.id) &&
        s.sessions.iter().any(|r|r.id==id && !r.archived && r.project_id==root.project_id)
}

pub(super) fn visible(s:&State)->Layout{
    let chat=s.root.has_slot(Slot::Chat);
    let code=s.root.has_slot(Slot::Editor);
    let mut layout=s.ui.panes.visible(|key|match key {
        EDITOR=>code && !components::disabled(s,"editor"),
        key if key.starts_with("plugin:")=>can_pin(s) && s.desktop.pane(key).is_some(),
        key=>code && chat && compatible(s,key) &&
            !components::disabled(s,if s.chat_pane(key){"chat"}else{"terminal"}),
    });
    let enabled=chat && !components::disabled(s,if s.terminal_session(){"terminal"}else{"chat"});
    if !enabled && layout.panes.len()>1{
        layout.panes.retain(|p|p!=MAIN);
        if layout.active==MAIN {layout.active=layout.panes[0].clone();}
    }
    if !code || !chat{layout.zoom=false;}
    if !s.ui.adjusted{layout.resize(s.theme.split);}
    layout
}

pub(crate) fn can_pin(s:&State)->bool{
    s.root.has_slot(Slot::Chat) && s.root.has_slot(Slot::Editor) && !components::disabled(s,"panel")
        && s.active().is_some_and(|session|s.machine(&session.id).is_empty() && !session.archived)
}
pub(crate) fn pinned(s:&State,key:&str)->bool{
    can_pin(s) && s.ui.panes.panes.iter().any(|k|k==key)
}
pub(crate) fn sidebar_tabs(s:&State,row:&Session)->(usize,usize){
    let running=|r:&Session|usize::from(r.view==saturn_base::protocol::SessionView::Terminal &&
        r.status!=saturn_base::protocol::SessionStatus::Exited);
    let members=members(s,row);
    let terminals=running(row)+members.iter().map(|r|running(r)).sum::<usize>();
    (members.len()+1,terminals)
}

pub(crate) fn panel_keys(s:&State)->Vec<String>{
    let layout=visible(s);
    if layout.zoom{vec![layout.active]}else{layout.window().panes}
}

/// The anchor owns the persisted workspace and "main" pane. Conversation
/// focus can change independently without replacing the pane layout.
pub(crate) fn focus_member(s:&mut State,id:&str,tx:&mut Tx)->bool{
    let key=if s.ui.root_session.as_deref()==Some(id){MAIN}
        else if compatible(s,id) && s.chat_pane(id){id}
        else{return false;};
    if !visible(s).panes.iter().any(|p|p==key){return false;}
    s.ui.focus(key);
    if s.active.as_deref()!=Some(id){
        s.active=Some(id.to_owned());
        s.reopen(tx);
    }
    if s.chat_pane(id){chat::focus(tx);}else{terminal::focus_id(s,id,tx);}
    true
}

pub(super) fn remove(s:&mut State,key:&str,tx:&mut Tx){
    if !s.ui.panes.panes.iter().any(|p|p==key) || key==MAIN{return;}
    s.ui.remove(key);
    if s.active.as_deref()==Some(key) {
        let next=visible(s).active;
        if s.chat_pane(&next) {s.active=Some(next);}
        else {s.active=s.ui.root_session.clone();}
        s.reopen(tx);
    }else{
        restore_connections(s,tx);
    }
}

pub(super) fn focus_input(s:&mut State,tx:&mut Tx){
    s.page.clear();
    let Some(id)=s.active.clone()else{return;};
    if !focus_member(s,&id,tx){chat::focus(tx);}
}

pub(super) fn attach(s:&mut State,id:&str,tx:&mut Tx){
    if !compatible(s,id){return;}
    if !s.chat_pane(id){s.attach_shell(id,tx);return;}
    let placement=s.ui.pending_split.take();
    if placement.is_some() || !s.ui.panes.panes.iter().any(|p|p==id){
        s.ui.place(id,placement);
    }
    if let Some(root)=s.ui.root_session.clone(){s.ui.parents.entry(id.into()).or_insert(root);}
    s.open(id,tx);
}

pub(crate) fn reconcile_panes(s:&mut State,tx:&mut Tx){
    if s.active.is_none(){return;}
    if s.workspace_session().is_none(){
        record(s);
        restore(s,false);
        s.reopen(tx);
        return;
    }
    // Keep unavailable entries in preferences until their machine returns.
    // A missing active side chat falls back to the anchor.
    if s.active!=s.ui.root_session && s.active.as_ref().is_none_or(|id|!compatible(s,id)||!s.chat_pane(id)){
        s.active=s.ui.root_session.clone();
        s.ui.focus(MAIN);
        s.reopen(tx);
        return;
    }
    sync(s,tx,false);
}

pub(crate) fn restore_connections(s:&mut State,tx:&mut Tx){sync(s,tx,true);}

fn sync(s:&mut State,tx:&mut Tx,focus:bool){
    let layout=visible(s);
    let mut ids=Vec::new();
    let mut chats=Vec::new();
    for key in &layout.panes {
        if key==EDITOR || key==MAIN || !compatible(s,key){continue;}
        if s.chat_pane(key){chats.push(key.clone());}
        else{ids.push(key.clone());}
    }
    s.ui.shell=ids.iter().find(|id|**id==layout.active).or_else(||ids.first()).cloned();
    let mut active=layout.active.clone();
    if let Some(root)=s.ui.root_session.clone(){
        if layout.active==MAIN {active=root.clone();}
        if s.terminal_session(){ids.insert(0,root);}
        else{chats.insert(0,root);}
    }
    chat::observe(s,&chats);
    if focus || !terminal::via(s) {terminal::sync(s,&ids,focus.then_some(active.as_str()),tx);}
    if focus && s.active.is_some(){
        if layout.active==EDITOR {tx.focus_when_shown("editor-code",false);}
        else if s.active.as_deref()==Some(&active) && s.chat_pane(&active) && s.ui.adjusted{chat::focus(tx);}
    }
}

pub(crate) fn prefix(s:&mut State,direction:&str,action:&str,tx:&mut Tx){
    s.ui.pending_split=Some(match direction{
        "-"=>Some(Mode::Rows),
        "v"|"%"=>Some(Mode::Columns),
        _=>None,
    });
    s.dispatch(action,tx);
    s.ui.pending_split=None;
}

impl Workspace{
    pub(crate) fn editor_open(&self)->bool{self.panes.panes.iter().any(|p|p==EDITOR)}

    pub(super) fn focus(&mut self,key:&str){
        if self.panes.active!=key && self.panes.panes.iter().any(|p|p==key) {
            self.panes.active=key.to_owned();
        }
    }

    pub(super) fn place(&mut self,key:&str,placement:Option<Option<Mode>>){
        if let Some(mode)=placement {
            self.panes.place(key,mode);
        }else if !self.panes.panes.iter().any(|p|p==key){
            if self.panes.mode==Mode::Tabs{
                let mode=self.panes.window().mode;
                self.panes.place(key,Some(if mode==Mode::Tabs{Mode::Columns}else{mode}));
            }else{
                if self.panes.panes.len()>=saturn_client::panes::MAX_PANES{return;}
                self.panes.hidden.retain(|p|p!=key);
                self.panes.panes.push(key.to_owned());
            }
        }
        self.focus(key);
        self.panes.zoom=false;
        self.adjusted=true;
    }

    pub(super) fn remove(&mut self,key:&str) {
        self.panes.remove(key,true);
        self.adjusted=true;
    }
}
