//! Window-local distribution selection. The startup path is the only
//! external layout a profile switch can restore. Neither a script nor a
//! synchronized preference can nominate a new path or activate daemon code.
use super::*;
use anyhow::{Context as _,Result,ensure};
use std::sync::mpsc;

#[derive(Default)]
pub(crate) struct Profiles {
    startup: Options,
    active: Option<String>,
    drafts:HashMap<String,scripts::Draft>,
    pending:Option<mpsc::Receiver<Result<Prepared,String>>>,
}

impl Profiles {
    pub fn from_options(options:&Options)->Self{
        Self{startup:options.clone(),active:options.profile.clone(),..Self::default()}
    }
    pub fn active(&self)->Option<&str>{self.active.as_deref()}
    pub fn minimal(&self)->bool{self.active()==Some("minimal")}
    fn key(&self)->&str{self.active().unwrap_or("startup")}
}

pub(crate) fn options(s:&State)->Vec<(String,String)>{
    let p=&s.settings.profiles;
    if p.startup.bundled{return Vec::new();}
    let mut list=vec![("standard".to_owned(),"Standard".into()),("minimal".to_owned(),"Minimal".into())];
    if !matches!(p.startup.profile.as_deref(),Some("standard"|"minimal")){
        list.insert(0,(p.startup.profile.clone().unwrap_or_else(||"startup".into()),
            p.startup.profile.clone().unwrap_or_else(||"Personal".into())));
    }
    list
}

struct Prepared{
    name:Option<String>,
    source:Option<PathBuf>,
    personal:Option<PathBuf>,
    watcher:Option<Watcher>,
    scene:Scene,
    book:view::ProfileBook,
    desktop:desktop::Desktop,
}

fn prepare(options:Options,wake:Waker)->Result<Prepared>{
    let primary=options.profile.is_none();
    let mut source=options.file();
    let personal=(primary && options.live && source.is_none()).then(||paths::paths().config.join("ui.rn"));
    if let Some(path)=personal.as_ref() && extensions::Host::new(options.live,false).trusts_layout(path){
        source=Some(path.clone());
    }
    let book=view::ProfileBook::load(&options)?;
    let (scene,watcher)=if let Some(path)=&source{
        let mut file=ProjectFile::new(path.clone());
        let next=layout::Snapshot::poll(&mut file,true)
            .context("The layout changed while opening it. Try again.")??;
        ensure!(next.source.is_some() || (options.path.is_none() && primary),"Missing layout {}",path.display());
        (next.scene,Some(Watcher::new(path.clone(),file,wake.clone())?))
    }else{
        (layout::Snapshot::profile(options.profile.as_deref())?.scene,None)
    };
    let desktop=desktop::Desktop::new(options.live,false).variant(options.profile.clone()).prepare(wake)?;
    Ok(Prepared{name:options.profile,source,personal,watcher,scene,book,desktop})
}

pub(crate) fn choose(s:&mut State,id:&str,tx:&mut Tx){
    if !options(s).iter().any(|(key,_)|key==id){return;}
    let profiles=&mut s.settings.profiles;
    if profiles.pending.is_some() || id==profiles.key(){return;}
    let mut next=profiles.startup.clone();
    if matches!(id,"minimal"|"standard"){
        next.profile=Some(id.to_owned());
        next.path=None;
    }
    let Some(wake)=s.settings.layout_wake.clone()else{return;};
    let (sender,receiver)=mpsc::sync_channel(1);
    let result=std::thread::Builder::new().name("saturn-switch-profile".into()).spawn(move||{
        let answer=prepare(next,wake.clone()).map_err(|e|format!("{e:#}"));
        let _=sender.send(answer);
        wake();
    });
    match result{
        Ok(_)=>profiles.pending=Some(receiver),
        Err(e)=>s.error=Some(e.to_string()),
    }
    tx.request_poll();
}

pub(crate) fn poll(s:&mut State,tx:&mut Tx)->bool{
    let Some(request)=&s.settings.profiles.pending else{return false;};
    let reply=match request.try_recv(){
        Err(mpsc::TryRecvError::Empty)=>return false,
        Err(e)=>Err(e.to_string()),
        Ok(r)=>r,
    };
    s.settings.profiles.pending=None;
    let next=match reply{
        Ok(next)=>next,
        Err(e)=>{s.error=Some(format!("Couldn’t switch desktop profile · {e}"));return true;}
    };
    if let Err(e)=next.desktop.install_editors(&mut s.editor){s.error=Some(e.to_string());return true;}
    let prefs=&mut s.settings;
    let p=&mut prefs.profiles;
    prefs.script.leave();
    p.drafts.insert(p.key().to_owned(),std::mem::take(&mut prefs.script));
    p.active=next.name;
    let active=p.key().to_owned();
    prefs.script=p.drafts.remove(&active).unwrap_or_default();
    prefs.path=next.source;
    prefs.personal=next.personal;
    s.watcher=next.watcher;
    s.desktop=next.desktop;
    let mut extensions=extensions::Host::new(!s.sample,p.active.is_some());
    if let Some(wake)=prefs.layout_wake.clone(){extensions.setup(wake);}
    s.extensions=extensions;
    s.install(next.scene);
    s.page.clear();
    next.book.enter(s,tx);
    s.notice=Some(format!("Desktop profile · {}",if active=="startup"{"Personal"}else{&active}));
    tx.request_poll();
    true
}

pub(super) fn switcher(s:&State,compact:bool)->Option<El>{
    let p=&s.settings.profiles;
    let t=&s.theme;
    let entries=options(s);
    if entries.is_empty(){return None;}
    let heading=label(if p.pending.is_some(){"Opening profile…"}else{"Desktop profile"},13.,560.,t.text);
    let mut buttons=row().center_y().gap(5.);
    for (name,title) in entries {
        let on=p.key()==name;
        let item=controls::pill(t,&format!("profile-{name}"),&title,on)
            .on_press(move|s:&mut State,tx:&mut Tx|choose(s,&name,tx));
        buttons=buttons.child(if p.pending.is_some(){item.inert().opacity(0.65)}else{item});
    }
    let container=if compact{col().gap(8.).child(heading)}else{row().center_y().child(heading).child(spring())};
    Some(container.w_full().radius(10.).padding(10.).fill(c(t.elevated)).child(buttons))
}
