//! Window-local layout preferences. Never load code, process instructions,
//! path names or RPC arguments from the previous web client's localStorage.
use super::*;
use anyhow::{Context as _, Result,ensure};
use serde::{Deserialize,Serialize};
use std::{
    collections::BTreeMap, fs::{self, File}, io::{Read,Write}, os::unix::fs::OpenOptionsExt,
    path::Path, sync::mpsc, thread,
};
use saturn_client::panes::{self,Layout,EDITOR,MAIN};
use saturn_rune::package::digest;

mod positions;
pub(crate) use positions::Position;

const MAX_FILE:u64=8*1024*1024;
const MAX_LAYOUTS:usize=8192;

#[derive(Clone, Debug, Default, PartialEq, Serialize,Deserialize)]
#[serde(default,deny_unknown_fields)]
pub(super) struct Preferences {
    pub panes:Layout,
    pub rail:Option<f32>,
    pub hidden:bool,
    pub adjusted:bool,
}

impl Preferences {
    pub fn fresh(ratio:f32,editor_active:bool,rows:bool,editor_first:bool)->Self{
        let mut panes=Layout::default();
        panes.ratio=ratio;
        panes.place(EDITOR,Some(if rows{Mode::Rows}else{Mode::Columns}));
        if editor_first{panes.panes.reverse();}
        if !editor_active {panes.active=MAIN.into();}
        Self{panes,..Default::default()}
    }
    fn remap(&mut self,mut convert:impl FnMut(&mut String)){
        for id in self.panes.panes.iter_mut().chain(self.panes.hidden.iter_mut())
            .chain(std::iter::once(&mut self.panes.active)).chain(self.panes.splits.iter_mut().flat_map(|g|&mut g.panes)) {
            if id!=MAIN && id!=EDITOR && !id.starts_with("plugin:"){convert(id);}
        }
    }
}

#[derive(Clone,Debug,PartialEq,Eq,PartialOrd,Ord,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Key {
    machine:String,
    session:String,
}

impl Key {
    fn new(machine:&str,id:&str)->(Self,String) {
        let (prefix,session)=if !machine.is_empty() && id.starts_with('@') && let Some((prefix,local))=id.split_once(':'){
            (format!("{prefix}:"),local)
        }else{(String::new(),id)};
        (Self{machine:machine.into(),session:session.into()},prefix)
    }
}

// Reverse lookup for a saved side chat or terminal. Keep machine names and
// raw IDs here, since the connection index can change on each restart.
type Owners=BTreeMap<Key,std::collections::BTreeSet<String>>;

fn index(owners:&mut Owners,key:&Key,prefs:&Preferences,remove:bool){
    for child in prefs.panes.panes.iter().chain(&prefs.panes.hidden) {
        if matches!(child.as_str(), MAIN | EDITOR) || child==&key.session ||
            child.starts_with('@') || !panes::session_key(child){continue;}
        let child=Key{machine:key.machine.clone(),session:child.clone()};
        if remove {
            if let Some(roots)=owners.get_mut(&child){
                roots.remove(&key.session);
                if roots.is_empty(){owners.remove(&child);}
            }
        }else{
            owners.entry(child).or_default().insert(key.session.clone());
        }
    }
}

#[derive(Default)]
pub(super) struct Book {
    records:BTreeMap<Key,Preferences>,
    owners:Owners,
    current:Option<(Key,String)>,
    previous:Option<Preferences>,
    writer:Option<Writer>,
    pub(super) rail:sidebar::Preferences,
    pub(super) drafts:drafts::Store,
    positions:positions::Store,
}

#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct FileData{
    version:u32,
    records:Vec<(Key,Preferences)>,
}

fn read(path:&Path)->Result<Option<Vec<u8>>>{
    let file=match rustix::fs::open(path, rustix::fs::OFlags::RDONLY|rustix::fs::OFlags::NOFOLLOW|
        rustix::fs::OFlags::NONBLOCK|rustix::fs::OFlags::CLOEXEC,rustix::fs::Mode::empty()){
        Err(rustix::io::Errno::NOENT)=>return Ok(None),
        result=>File::from(result?),
    };
    ensure!(file.metadata()?.is_file(),"Invalid workspace storage");
    let mut buffer=vec![];
    file.take(MAX_FILE+1).read_to_end(&mut buffer)?;
    ensure!(buffer.len()<=MAX_FILE as usize,"Workspace storage exceeds 8 MiB");
    Ok(Some(buffer))
}

fn save(path:&Path,records:&BTreeMap<Key,Preferences>)->Result<()> {
    let bytes=serde_json::to_vec(&FileData{version:2,records:records.clone().into_iter().collect()})?;
    write(path, &bytes)
}

fn write(path:&Path,bytes:&[u8])->Result<()> {
    let dir=path.parent().unwrap();
    let mut tmp=tempfile::NamedTempFile::new_in(dir)?;
    ensure!(bytes.len()<=MAX_FILE as usize,"Workspace storage exceeds 8 MiB");
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

enum Change {
    Layout(Key, Preferences),
    Rail(Box<sidebar::Preferences>),
    Draft(Box<drafts::Change>),
    Position(positions::Change),
}

struct Writer {
    changes:Option<mpsc::Sender<Change>>,
    errors:mpsc::Receiver<String>,
    handle:Option<thread::JoinHandle<()>>,
    _lease: File,
}

impl Drop for Writer{
    fn drop(&mut self){
        self.changes.take();
        if let Some(thread)=self.handle.take(){let _=thread.join();}
    }
}

impl Book {
    pub(super) fn open(state:&Path,profile:&str,name:Option<&str>)->Result<Self>{
        let dir=state.join("rune/workspaces");
        fs::create_dir_all(&dir)?;
        ensure!(dir.symlink_metadata()?.is_dir(),"Expected a workspace directory");
        let profile=digest(profile);
        let mut chosen=None;
        for index in 1..=64{
            let tag=name.map(str::to_owned).unwrap_or_else(||format!("window-{index}"));
            ensure!(saturn_rune::package::id(&tag),"Invalid window name");
            let path=dir.join(format!("{}-{tag}.json",&profile[..24]));
            let file=File::options().write(true).create(true).truncate(false).mode(0o600)
                .custom_flags((rustix::fs::OFlags::NOFOLLOW|rustix::fs::OFlags::NONBLOCK).bits() as i32)
                .open(path.with_extension("lock"))?;
            ensure!(file.metadata()?.is_file(),"Expected a workspace lock file");
            match file.try_lock(){
                Ok(())=>{chosen=Some((path,file));break;}
                Err(std::fs::TryLockError::WouldBlock) if name.is_none()=>continue,
                Err(e)=>return Err(anyhow::anyhow!("Cannot lock window {tag}: {e}")),
            }
        }
        let (path,lease)=chosen.context("No free desktop window slot")?;
        let mut records=BTreeMap::new();
        if let Some(bytes)=read(&path)?{
            let data:FileData=serde_json::from_slice(&bytes)?;
            ensure!(data.version==2 && data.records.len()<=MAX_LAYOUTS,"Unsupported workspace data");
            records.extend(data.records);
        } else if let Some(bytes)=read(&state.join("rune/workspace-v1.json"))? {
            // Import the old format once. It had no reliable association
            // between a remote name and its possibly identical session IDs.
            let migration:Value=serde_json::from_slice(&bytes)?;
            let map=migration.as_object().context("Expected a workspace export")?;
            ensure!(map.len()<=MAX_LAYOUTS,"Too many saved workspaces");
            for (id,value) in map{
                if !panes::session_key(id) || id.starts_with('@') || !value.is_object(){continue;}
                let (key,_)=Key::new("",id);
                records.insert(key, Preferences{panes:Layout::restore(value),adjusted:true,..Default::default()});
            }
            save(&path,&records)?;
        }
        // The layout v2 schema remains readable by previous native clients.
        // The sidecar is protected by the same per-profile and window lease.
        let rail_path=path.with_extension("rail.json");
        let rail=read(&rail_path)?.map(|v|serde_json::from_slice::<sidebar::Preferences>(&v))
            .transpose()?.unwrap_or_default();
        rail.validate()?;
        let draft_path=path.with_extension("drafts.json");
        let drafts=read(&draft_path)?.map(|v|serde_json::from_slice::<drafts::Store>(&v))
            .transpose()?.unwrap_or_default();
        drafts.validate()?;
        let mut unsent=drafts.clone();
        let (tx,rx)=mpsc::channel();
        let (errors,problems)=mpsc::sync_channel(1);
        let positions_path=path.with_extension("positions.json");
        let (positions,writable)=match positions::Store::load(&positions_path){
            Ok(loaded)=>(loaded,true),
            Err(e)=>{
                let _=errors.try_send(format!("Cannot restore reading positions · {e:#}"));
                (positions::Store::default(),false)
            }
        };
        let mut reading=positions.clone();
        let mut pending=records.clone();
        let handle=thread::Builder::new().name("saturn-split-layout".into()).spawn(move||{
            while let Ok(mut change)=rx.recv(){
                let mut rail=None;
                let mut prompts=false;
                let mut layout=false;
                let mut scrolled=false;
                // Fold drag events. A disconnect bypasses the delay at exit.
                let start=std::time::Instant::now();
                loop {
                    match change {
                        Change::Layout(key,value)=>{pending.insert(key,value);layout=true;}
                        Change::Rail(value)=>rail=Some(value),
                        Change::Position(delta)=>scrolled|=reading.apply(&delta),
                        Change::Draft(value)=>{unsent.apply(*value);prompts=true;}
                    }
                    if start.elapsed()>=std::time::Duration::from_secs(1){break;}
                    let Ok(next)=rx.recv_timeout(std::time::Duration::from_millis(220)) else{break;};
                    change=next;
                }
                if layout && let Err(e)=save(&path,&pending){let _=errors.try_send(format!("Cannot save window layout · {e:#}"));}
                if scrolled && writable && let Err(e)=reading.write(&positions_path){
                    let _=errors.try_send(format!("Cannot save reading position · {e:#}"));
                }
                if prompts{
                    let result=unsent.validate().and_then(|_|write(&draft_path,&serde_json::to_vec(&unsent)?));
                    if let Err(e)=result {let _=errors.try_send(format!("Cannot save draft · {e:#}"));}
                }
                if let Some(value)=rail {
                    let result=value.validate().and_then(|_| write(&rail_path,&serde_json::to_vec(&value)?));
                    if let Err(e)=result {let _=errors.try_send(format!("Cannot save thread settings · {e:#}"));}
                }
            }
        })?;
        let mut owners=Owners::new();
        for (root,prefs) in &records {index(&mut owners,root,prefs,false);}
        Ok(Self{writer:Some(Writer{changes:Some(tx),errors:problems,handle:Some(handle),_lease:lease}),rail,drafts,positions,records,owners,..Default::default()})
    }

    pub(super) fn position(&self,key:&str)->Option<&Position>{
        self.positions.get(key)
    }

    pub(super) fn save_position(&mut self,change:positions::Change){
        if self.positions.apply(&change) && let Some(changes)=self.writer.as_ref().and_then(|w|w.changes.as_ref()){
            let _=changes.send(Change::Position(change));
        }
    }

    pub(super) fn save_draft(&mut self,delta:drafts::Change){
        if let Some(changes)=self.writer.as_ref().and_then(|w|w.changes.as_ref()){
            let _=changes.send(Change::Draft(Box::new(delta.clone())));
        }
        self.drafts.apply(delta);
    }

    pub(super) fn save_rail(&self,prefs:&sidebar::Preferences) {
        if let Some(changes)=self.writer.as_ref().and_then(|w|w.changes.as_ref()){
            let _=changes.send(Change::Rail(Box::new(prefs.clone())));
        }
    }

    pub(super) fn owners(&self,machine:&str,id:&str)->impl Iterator<Item=String> + '_ {
        let (key,prefix)=Key::new(machine,id);
        self.owners.get(&key).into_iter().flatten().map(move|local|format!("{prefix}{local}"))
    }

    pub(super) fn saved_tabs(&self,machine:&str,id:&str)->Option<Layout>{
        let (key,prefix)=Key::new(machine,id);
        let mut prefs=self.records.get(&key)?.clone();
        prefs.remap(|id|if !prefix.is_empty() && !id.starts_with('@') {*id=format!("{prefix}{id}")});
        Some(prefs.panes)
    }

    pub(super) fn enter(&mut self,machine:&str,session:Option<&str>)->Option<Preferences>{
        self.current=session.map(|id|Key::new(machine,id));
        self.previous=None;
        let (key,prefix)=self.current.as_ref()?;
        let mut prefs=self.records.get(key)?.clone();
        prefs.remap(|id|if !prefix.is_empty() && !id.starts_with('@') {*id=format!("{prefix}{id}")});
        prefs.rail=prefs.rail.filter(|v|v.is_finite()).map(|v|v.clamp(160.,760.));
        self.previous=Some(prefs.clone());
        Some(prefs)
    }

    pub(super) fn error(&self)->Option<String>{
        self.writer.as_ref().and_then(|w|w.errors.try_recv().ok())
    }

    pub(super) fn record(&mut self,prefs:Preferences)->Option<String>{
        let error=self.error();
        let Some((key,prefix))=&self.current else{return error;};
        if self.previous.as_ref()==Some(&prefs){return error;}
        self.previous=Some(prefs.clone());
        if self.records.len()>=MAX_LAYOUTS && !self.records.contains_key(key){return Some("Too many saved windows".into());}
        let mut normalized=prefs;
        normalized.remap(|id|if let Some(local)=id.strip_prefix(prefix.as_str()){*id=local.to_owned();});
        if let Some(old)=self.records.insert(key.clone(),normalized.clone()){
            index(&mut self.owners,key,&old,true);
        }
        index(&mut self.owners,key,&normalized,false);
        if let Some(tx)=self.writer.as_ref().and_then(|w|w.changes.as_ref())
            && tx.send(Change::Layout(key.clone(),normalized)).is_err(){
            return Some("Workspace writer stopped".into());
        }
        error
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn separate_windows_profiles_and_remote_ids_survive_restart()->Result<()>{
        let dir=tempfile::tempdir()?;
        let mut a=Book::open(dir.path(),"standard",None)?;
        let mut b=Book::open(dir.path(),"standard",None)?;
        let mut first=Preferences::fresh(35.,true,false,false);
        first.rail=Some(313.);
        assert!(a.enter("thor",Some("@1:same")).is_none());
        first.panes.place("@1:terminal",Some(Mode::Rows));
        assert!(a.record(first).is_none());
        assert!(a.enter("lab",Some("@2:same")).is_none());
        assert!(b.enter("thor",Some("@1:same")).is_none());
        b.record(Preferences::fresh(71.,false,true,true));
        drop(a);
        drop(b);
        let mut a=Book::open(dir.path(),"standard",None)?;
        let mut b=Book::open(dir.path(),"standard",None)?;
        let prefs=a.enter("thor",Some("@2:same")).unwrap();
        assert_eq!(prefs.rail,Some(313.));
        assert_eq!(prefs.panes.active,"@2:terminal");
        assert_eq!(a.owners("thor","@2:terminal").collect::<Vec<_>>(),["@2:same"]);
        assert!(a.owners("lab","@2:terminal").next().is_none());
        assert!(a.owners("","terminal").next().is_none());
        assert!(a.record(Preferences::fresh(35.,true,false,false)).is_none());
        assert!(a.owners("thor","@2:terminal").next().is_none());
        assert_eq!(prefs.panes.window().ratio,35.);
        assert_eq!(b.enter("thor",Some("@1:same")).unwrap().panes.active,MAIN);
        let mut other=Book::open(dir.path(),"minimal",None)?;
        assert!(other.enter("thor",Some("@1:same")).is_none());
        assert!(Book::open(dir.path(),"standard",Some("window-1")).is_err());
        Ok(())
    }
    #[test]
    fn import_is_data_only_one_time_and_keeps_source_for_rollback()->Result<()>{
        let dir=tempfile::tempdir()?;
        fs::create_dir(dir.path().join("rune"))?;
        let path=dir.path().join("rune/workspace-v1.json");
        let raw=r#"{"one":{"panes":["editor","main","main","bad/key"],"ratio":-1,"mode":"rows","active":"editor","action":"run this"},"@1:one":{"panes":["editor"]}}"#;
        fs::write(&path,raw)?;
        let mut book=Book::open(dir.path(),"standard",Some("primary"))?;
        let panes=book.enter("",Some("one")).unwrap().panes;
        assert_eq!(panes.panes,[EDITOR,MAIN]);
        assert_eq!(panes.ratio,20.);
        assert_eq!(panes.mode, Mode::Rows);
        assert!(book.enter("lab",Some("@1:one")).is_none());
        assert_eq!(fs::read_to_string(&path)?,raw);
        drop(book);
        fs::write(&path,"{}")?;
        let mut reopened=Book::open(dir.path(),"standard",Some("primary"))?;
        assert_eq!(reopened.enter("",Some("one")).unwrap().panes,panes);
        Ok(())
    }
}
