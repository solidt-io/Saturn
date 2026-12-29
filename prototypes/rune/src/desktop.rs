//! Device-local packages, compiled on a worker and installed atomically. No
//! socket answer can grant a desktop permission or provide executable bytes.
mod profile;
mod worker;
mod panel;
mod edit;
pub mod view;
pub(crate) use panel::{open,render,submit};
use crate::*;
use anyhow::{Context as _, Result,ensure};
use saturn_rune::{
    editor::{Approved,Programs},
    package::{self,Directory,Release,Snapshot},
    ui::{self,Component,Widget},
};
use serde::{Deserialize,Serialize};
use std::{
    collections::{BTreeMap,BTreeSet},
    path::Path,
    sync::{Arc,mpsc},
    time::Duration,
};
use profile::Profile;

#[derive(Default)]
struct Generation {
    replaced:BTreeMap<String,String>,
    editors:Vec<Approved>,
    components:BTreeMap<String,Component>,
    fallbacks:BTreeMap<String,String>,
    panels:BTreeMap<String,Panel>,
}
struct Panel {
    provider:String,
    checksum:String,
    name:String,
    glyph:String,
    query:String,
    source:String,
    body:Node,
}

impl Generation {
    fn build(profile:&Profile)->Result<Self>{
        let mut active=BTreeMap::new();
        for (id,p) in profile.packages.iter().filter(|(_,p)|p.enabled){
            let release=p.release.release()?;
            ensure!(*id==release.manifest.id && release.manifest.grants==p.grants,"{id} needs permission review");
            active.insert(id.clone(),release);
        }
        let resolution=package::resolve(active.values().map(|r|&r.manifest))?;
        let mut result=Self{replaced:resolution.replaced,..Self::default()};
        for id in resolution.active {
            let r=&active[&id];
            let m=&r.manifest;
            let supported = m.supports_renderer("desktop");
            ensure!(supported || m.entry.ui.is_some() && !m.fallback.is_empty(),
                "No desktop renderer or fallback in {id}");
            if supported && m.entry.editor.is_some(){result.editors.push((r.clone(),profile.packages[&id].grants.clone()));}
            if m.entry.ui.is_some(){
                let layout=ui::compile_package(r).with_context(||format!("{} · {}",m.name,m.entry.ui.as_deref().unwrap()))?;
                for key in layout.fallbacks {
                    let reason = if supported {
                        format!("{id} uses a fallback for unavailable slot {key}.")
                    } else {
                        format!("{id} supports {}. Its desktop fallback for {key} is {}.",
                            m.renderers.join(", "), m.fallback[&key])
                    };
                    result.fallbacks.insert(key, reason);
                }
                for (key,provider) in layout.components {
                    if let Some(content)=&provider.content{layout::validate_icons(content)?;}
                    ensure!(result.components.insert(key.clone(),provider).is_none(),"Conflicting component providers for {key}");
                }
                if let Node::Widget(Widget::Panel{id:key,name,icon,query,body})=layout.root{
                    ensure!(icons::lookup(&icon).is_some(),"Unknown panel icon {icon}");
                    layout::validate_icons(&body)?;
                    let file=m.entry.ui.as_deref().unwrap();
                    let line=r.file(file)?.lines().position(|line|!line.trim_start().starts_with("//") && line.contains("ui::panel("));
                    let mut source=format!("{id} · {file}");
                    if let Some(line)=line{source.push_str(&format!(":{}",line+1));}
                    let panel=Panel{provider:id.clone(),checksum:r.daemon_checksum(),name,glyph:icon,query,source,body:*body};
                    ensure!(result.panels.insert(key.clone(),panel).is_none(),"Multiple panels called {key}");
                }
            }
        }
        for (page,panel) in &result.panels {
            if let Some(spec)=ui::view_surface(page) && let Some(other)=result.components.get(spec.id) {
                anyhow::bail!("{} and {} both provide {}. Declare an explicit replacement or disable one provider.",panel.provider,other.source,spec.id);
            }
        }
        let errors=Programs::default().replace(result.editors.clone());
        ensure!(errors.is_empty(),"{}",errors.join("\n"));
        Ok(result)
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Operation {Install, Develop, Update, Disable, Enable, Forget, Pin, Unpin, Rollback}
#[derive(Clone)]
struct Change{operation:Operation, id:String, revision:u64, digest:String, stamp:Option<String>}

#[derive(Default)]
struct ClientState {
    profile:Profile,
    available:BTreeMap<String,Release>,
    stamps:BTreeMap<String,String>,
    installed:BTreeMap<String,Release>,
    builtins:BTreeSet<String>,
    errors:BTreeMap<String,String>,
    generation:Generation,
}

#[derive(Default)]
pub struct Desktop {
    state:Arc<ClientState>,
    edit:edit::Workspace,
    review:Option<Change>,
    worker:Option<worker::Worker>,
    busy:bool,
    problem:Option<String>,
    details:Option<String>,
    views:BTreeMap<String,panel::State>,
    ticket:u64,
    live:bool,
    bundled:bool,
    variant:Option<String>,
}

pub(crate) struct Installation<'a>{
    pub manifest:&'a package::Manifest,
    pub builtin:bool,
    pub enabled:bool,
    pub replaced:Option<&'a str>,
    pub issue:Option<&'a str>,
}

impl Desktop {
    pub(crate) fn installed(&self)->impl Iterator<Item=Installation<'_>>{
        let state=&self.state;
        state.installed.iter().map(|(id,r)|{
            let replaced=state.generation.replaced.get(id).map(String::as_str);
            Installation {manifest:&r.manifest,builtin:state.builtins.contains(id),
                enabled:state.profile.packages[id].enabled && replaced.is_none(),replaced,
                issue:state.errors.get(id).map(String::as_str)}
        })
    }

    pub(crate) fn inspect(&mut self, id:&str){
        self.details=Some(id.to_owned());
        self.review=None;
    }

    pub fn new(live:bool,bundled:bool)->Self{Self{live,bundled,..Self::default()}}
    pub fn variant(mut self,name:Option<String>)->Self{self.variant=name;self}
    /// Called off the UI thread. A switch only installs a complete, validated
    /// generation, keeping the previous worker on any profile error.
    pub fn prepare(mut self,wake:Waker)->Result<Self>{
        if self.interactive(){
            let worker=worker::Worker::new(paths::paths(),wake,self.variant.clone())?;
            self.state=worker.rx.recv_timeout(Duration::from_secs(30))?.map_err(anyhow::Error::msg)?;
            self.worker=Some(worker);
        }
        Ok(self)
    }
    pub fn install_editors(&self,editor:&mut editor::Editor)->Result<()>{
        if self.interactive(){editor.set_packages(self.state.generation.editors.clone())?;}
        Ok(())
    }
    fn request(&mut self,change:Option<Change>){
        let Some(worker)=&self.worker else{return;};
        self.problem=None;
        if worker.tx.try_send(change).is_err(){
            self.problem=Some("The desktop plugin worker is busy. Retry in a moment.".into());
        }else{self.busy=true;}
    }
    pub fn interactive(&self)->bool{self.live && !self.bundled}
    pub fn refresh(&mut self){self.request(None);}
    pub fn setup(&mut self,wake:Waker){
        if !self.live || self.bundled{return;}
        match worker::Worker::new(paths::paths(),wake,self.variant.clone()){
            Ok(worker)=>{self.worker=Some(worker);self.busy=true;}
            Err(e)=>self.problem=Some(e.to_string()),
        }
    }

    pub fn component(&self,id:&str)->Option<&Component>{self.state.generation.components.get(id)}
    pub fn fallback(&self,id:&str)->Option<&str>{
        self.state.generation.fallbacks.get(id).map(String::as_str)
    }
    pub fn panel_owner(&self,id:&str)->Option<&str>{
        self.state.generation.panels.get(id).map(|p|p.provider.as_str())
    }
    pub fn panels(&self)->impl Iterator<Item=(&str,&str,&str)>{
        self.state.generation.panels.iter().filter(|(id,_)|ui::view_surface(id).is_none())
            .map(|(id,p)|(id.as_str(),p.name.as_str(),p.glyph.as_str()))
    }
    pub fn panel_declaration(&self,id:&str)->Option<(&str,&str,&Node)>{
        self.state.generation.panels.get(id).map(|p|(p.source.as_str(),p.query.as_str(),&p.body))
    }
    pub fn page_panel(&self,id:&str)->Option<(&str,&str)>{
        if !ui::view_surface(id)?.page(){return None;}
        self.state.generation.panels.get(id).map(|p|(p.name.as_str(),p.glyph.as_str()))
    }
    pub fn has_view_registration(&self,id:&str)->bool{
        self.state.installed.values().any(|r|r.manifest.entry.ui.is_some() && r.manifest.views.iter().any(|v|v==id))
    }
}

pub fn poll(s:&mut State,tx:&mut Tx)->bool{
    let mut dirty=false;
    while let Some(answer)=s.desktop.worker.as_ref().and_then(|w|w.rx.try_recv().ok()){
        dirty=true;
        s.desktop.busy=false;
        match answer {
            Ok(state)=>{
                let old=&s.desktop.state;
                let editors=|g:&Generation|g.editors.iter().map(|(r,grants)|(r.checksum.clone(),grants.clone())).collect::<Vec<_>>();
                if old.profile.revision==0 || editors(&old.generation)!=editors(&state.generation) {
                    if let Err(e)=s.editor.set_packages(state.generation.editors.clone()){s.desktop.problem=Some(e.to_string());continue;}
                }
                s.desktop.state=state;
                crate::view::components::subscribe(s);
                s.desktop.problem=None;
                if let Some(id)=s.page.strip_prefix("panel:") && !s.desktop.state.generation.panels.contains_key(id) {
                    s.page.clear();
                }
                s.desktop.invalidate(None);
                if s.ui.inspector && crate::view::components::disabled(s,"inspector"){
                    s.ui.inspector=false;
                    inspector::close(s,tx);
                }
            }
            Err(e)=>s.desktop.problem=Some(e),
        }
    }
    dirty | panel::poll(s,tx)
}

#[cfg(test)]
mod tests;
