//! Panel identity includes its provider, session and project. Only a
//! user gesture may run an action. Automatic refreshes use packages.read.
use super::{Desktop,Panel};
use crate::{State as Window,settings,style::*,view::{self,components}};
use rune_ui::{El, Tx,col,row};
use serde_json::{Value,json};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct State{
    scope:String,
    checksum:String,
    project:Option<String>,
    epoch:u64,
    busy:bool,
    dirty:bool,
    rows:Vec<Value>,
    error:Option<String>,
}

fn panel<'a>(desktop:&'a Desktop,id:&str)->Option<&'a Panel>{desktop.state.generation.panels.get(id)}

impl Desktop {
    pub fn pane_key(&self,id:&str)->Option<String>{
        self.panel_owner(id).map(|owner|format!("plugin:{owner}/{id}"))
    }
    pub fn pane<'a>(&self,key:&'a str)->Option<(&'a str,&str,&str)>{
        let (owner,id)=key.strip_prefix("plugin:")?.split_once('/')?;
        let p=panel(self,id)?;
        (owner==p.provider).then_some((id,&p.name,&p.glyph))
    }
    pub fn invalidate(&mut self,provider:Option<&str>){
        for (id,state) in &mut self.views{
            if provider.is_none_or(|key|self.state.generation.panels.get(id).is_some_and(|p|p.provider==key)){
                state.dirty=true;
            }
        }
    }
    pub fn revision(&self)->u64{self.state.profile.revision}
}

fn project(s:&Window)->Option<String>{s.active().map(|x|x.project_id.clone())}

fn mounted(s:&Window)->BTreeSet<String>{
    if let Some(id)=s.page.strip_prefix("panel:"){
        return panel(&s.desktop,id).map(|_|id.to_owned()).into_iter().collect();
    }
    if s.desktop.page_panel(&s.page).is_some()
        && saturn_rune::ui::view_surface(&s.page).is_some_and(|spec|components::wraps(s,spec.id))
        && settings::packages::visible(s,&s.page) {
        return BTreeSet::from([s.page.clone()]);
    }
    if !s.page.is_empty() || s.desktop.state.generation.panels.is_empty(){return BTreeSet::new();}
    view::panel_keys(s).into_iter().filter_map(|key|s.desktop.pane(&key).map(|(id,_,_)|id.to_owned())).collect()
}

fn verified(s:&Window,id:&str,command:&str)->Result<Value,String>{
    let Some(p)=panel(&s.desktop,id)else{return Err("Panel removed".into());};
    if !s.commands.trusted || s.active().is_some_and(|x|!s.machine(&x.id).is_empty()){
        return Err("Choose a local project to work with this package.".into());
    }
    let catalog=settings::packages::catalog(s);
    let daemon=catalog["packages"].as_array().and_then(|list|list.iter().find(|r|r["id"]==p.provider && r["enabled"]==true));
    let Some(daemon)=daemon else{
        return Err(format!("Enable {} under Plugins → Features on this machine.",p.provider));
    };
    if daemon["daemonChecksum"]!=p.checksum{
        return Err("The daemon has a different release. Review both package versions before continuing.".into());
    }
    if !daemon["commands"].as_array().is_some_and(|list|list.iter().any(|cmd|cmd["id"]==command)){
        return Err(format!("{} does not publish the command {command}.",p.provider));
    }
    Ok(json!({"id":p.provider,"revision":catalog["revision"],"sessionId":s.active,"workspace":project(s),"command":command}))
}

fn request(s:&mut Window,id:&str,command:&str,args:Value,read:bool,inputs:Vec<(String,String)>,tx:&mut Tx){
    let params=verified(s,id,command);
    let scope=components::scope(s,id);
    let Some(state)=s.desktop.views.get_mut(id)else{return;};
    if state.scope!=scope || state.busy{return;}
    state.dirty=false;
    let mut params=match params{
        Ok(params)=>params,
        Err(e)=>{state.rows.clear();state.error=Some(e);return;}
    };
    params["args"]=args;
    state.busy=true;
    state.error=None;
    s.desktop.ticket=s.desktop.ticket.wrapping_add(1);
    state.epoch=s.desktop.ticket;
    let epoch=state.epoch;
    let id=id.to_owned();
    s.request("",if read{"packages.read"}else{"packages.run"},params,move|s,reply,tx|{
        if components::scope(s,&id)!=scope{return;}
        let Some(state)=s.desktop.views.get_mut(&id)else{return;};
        if state.epoch!=epoch || state.scope!=scope{return;}
        state.busy=false;
        match reply{
            Err(e)=>{state.error=Some(e);if read{state.rows.clear();}},
            Ok(Value::Array(rows)) if read=>state.rows=rows,
            Ok(_) if read=>state.error=Some("Expected a list of rows from this panel selector.".into()),
            Ok(_)=>{
                state.dirty=true;
                components::clear(s,&scope,&inputs);
            }
        }
        tx.request_poll();
    });
    tx.request_poll();
}

/// Diff by mounted provider. Data events received during a request collapse
/// into a single follow-up read. A write is never replayed on reconnect.
pub(super) fn poll(s:&mut Window,tx:&mut Tx)->bool{
    if s.desktop.views.is_empty() && s.desktop.state.generation.panels.is_empty(){return false;}
    let current=mounted(s);
    let count=s.desktop.views.len();
    s.desktop.views.retain(|id,_|current.contains(id));
    let mut changed=s.desktop.views.len()!=count;
    for id in current {
        let scope=components::scope(s,&id);
        let project=project(s);
        let p=&s.desktop.state.generation.panels[&id];
        let state=s.desktop.views.entry(id.clone()).or_default();
        if state.scope!=scope || state.checksum!=p.checksum || state.project!=project {
            *state=State{scope,checksum:p.checksum.clone(),project,dirty:true,..Default::default()};
            changed=true;
        }
        if state.dirty && !state.busy{
            state.dirty=false;
            if !p.query.is_empty(){
                let query=p.query.clone();
                request(s,&id,&query,json!({}),true,vec![],tx);
                changed=true;
            }
        }
    }
    changed
}

pub(crate) fn open(s:&mut Window,id:&str,tx:&mut Tx){
    if panel(&s.desktop,id).is_none(){s.error=Some("The desktop panel was removed.".into());return;}
    if s.desktop.page_panel(id).is_some(){
        if !settings::packages::visible(s,id){return;}
        s.page=id.to_owned();
    }else if let Some(key)=s.desktop.pane_key(id) && view::pinned(s,&key){
        s.page.clear();
        s.dispatch(&format!("pane-focus:{key}"),tx);
    }else{
        s.page=format!("panel:{id}");
    }
    if let Some(state)=s.desktop.views.get_mut(id){state.dirty=true;}
    poll(s,tx);
}

pub(crate) fn submit(s:&mut Window,revision:u64,scope:&str,command:&str,args:Value,inputs:Vec<(String,String)>,tx:&mut Tx){
    if revision!=s.desktop.revision(){return;}
    if let Some(id)=mounted(s).into_iter().find(|id|scope==components::scope(s,id)){
        request(s,&id,command,args,false,inputs,tx);
    }
}

pub(crate) fn render(s:&Window,id:&str)->El{
    let t=&s.theme;
    let Some(p)=panel(&s.desktop,id)else{return label("Panel disabled",14.,500.,t.muted);};
    let identity=components::scope(s,id);
    let project=project(s);
    let empty=State::default();
    let state=s.desktop.views.get(id).filter(|v|v.scope==identity && v.checksum==p.checksum && v.project==project).unwrap_or(&empty);
    let key=s.desktop.pane_key(id).unwrap();
    let pinned=view::pinned(s,&key) && s.page.is_empty();
    let button_key=|name:&str|if pinned{format!("panel-{name}-{id}")}else{format!("panel-{name}")};
    let mut title=row().w_full().center_y().gap(10.)
        .child(row().size(34.,34.).radius(10.).center().fill(c(t.selected)).child(icon(&p.glyph,18.,t.accent)))
        .child(col().grow(1.).min_w(0.).gap(3.).child(label(&p.name,if pinned{15.}else{20.},620.,t.text).truncate())
            .child(label(format!("{}   ·   {} {}",p.provider,state.rows.len(),if state.rows.len()==1{"row"}else{"rows"}),12.,450.,t.dim).truncate()));
    if !pinned && view::can_pin(s){
        title=title.child(button("panel-split","Keep beside the current pane",format!("pane-pin:{key}"))
            .h(32.).px(10.).gap(6.).child(icon("lanes",15.,t.accent)).child(label("Split",13.,520.,t.text)));
    }
    title=title.child(button(button_key("refresh"),"Refresh",format!("panel:{id}")).size(32.,32.).child(icon("refresh",16.,t.muted)))
        .child(button(button_key("close"),"Return to workspace",if pinned{format!("close-pane:{key}")}else{"chat".into()})
            .size(32.,32.).child(icon("x",16.,t.muted)));
    let mut body=col().key(format!("package-panel-{id}")).label(p.name.clone()).max_w(930.).w_full().h_full()
        .min_h(0.).min_w(0.).px(if pinned{14.}else{32.}).py(if pinned{14.}else{28.}).gap(if pinned{12.}else{20.}).child(title);
    if let Some(error)=&state.error{body=body.child(label(error,13.,500.,t.error).wrap());}
    let mut content=components::panel(s,id,&state.rows,&p.body).grow(1.).min_h(0.);
    if state.busy{content=content.inert().opacity(0.65);}
    surface(t).w_full().h_full().items_center().child(body.child(
        col().w_full().h(0.).grow(1.).min_h(0.).fill(c(t.elevated)).border(1.,c(t.divider))
            .radius(14.).padding(if pinned{12.}else{18.}).child(content)))
}
