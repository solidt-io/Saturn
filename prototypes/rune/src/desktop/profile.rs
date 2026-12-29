use super::*;
use std::{fs,io::{Read,Write}};
const MAX_LOCK:u64=32*1024*1024;

#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Install {
    pub release:Snapshot,
    pub grants:Vec<String>,
    pub stamp:Option<String>,
    pub enabled:bool,
    pub editable:bool,
    pub pinned:bool,
    pub previous:Option<Snapshot>,
}

impl Install {
    fn new(release:&Release,stamp:Option<String>,editable:bool)->Self{
        Self{release:release.snapshot.clone(),grants:release.manifest.grants.clone(),stamp,
            enabled:true,editable,pinned:false,previous:None}
    }
    fn switch(&mut self,release:&Release,editable:bool){
        self.previous=Some(std::mem::replace(&mut self.release,release.snapshot.clone()));
        self.grants=release.manifest.grants.clone();
        self.editable=editable;
        self.enabled=true;
    }
}

#[derive(Default,Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    pub revision:u64,
    pub packages:BTreeMap<String,Install>,
}

fn read(path:&Path)->Result<Option<String>>{
    use rustix::fs::{open,Mode,OFlags};
    let flags=OFlags::RDONLY|OFlags::NOFOLLOW|OFlags::CLOEXEC|OFlags::NONBLOCK;
    let file=match open(path,flags,Mode::empty()){
        Ok(fd)=>fs::File::from(fd),
        Err(rustix::io::Errno::NOENT)=>return Ok(None),
        Err(e)=>return Err(e.into())
    };
    ensure!(file.metadata()?.is_file(),"Expected a regular file for {}",path.display());
    let mut data=String::new();
    file.take(MAX_LOCK+1).read_to_string(&mut data)?;
    ensure!(data.len()<=MAX_LOCK as usize,"Desktop package profile exceeds 32 MiB");
    Ok(Some(data))
}

pub(super) struct Store {
    pub root:PathBuf,
    path:PathBuf,
    selection:PathBuf,
    variant:Option<String>,
    bundled:BTreeMap<String,Release>,
}

impl Store {
    pub fn new(paths:paths::Paths)->Result<Self>{
        let builtins=saturn_distribution::desktop()?.into_iter().map(|s|s.release()).collect::<Result<Vec<_>>>()?;
        Ok(Self {
            root:paths.config.join("extensions"),
            selection:paths.config.join("profiles/desktop.toml"),
            variant:None,
            path:paths.state.join("rune/desktop-packages.json"),
            bundled:builtins.into_iter().map(|r|(r.manifest.id.clone(),r)).collect(),
        })
    }

    pub fn named(paths:paths::Paths,variant:Option<String>)->Result<Self>{
        let mut store=Self::new(paths)?;
        if let Some(name)=&variant{
            ensure!(package::id(name),"Invalid desktop profile name");
            store.path.set_file_name(format!("desktop-packages-{name}.json"));
            store.selection.pop();
            store.selection.push(name);
            store.selection.push("desktop.toml");
        }
        store.variant=variant;
        Ok(store)
    }

    pub fn initialize(&self)->Result<Profile>{
        let profile=self.load()?;
        if self.modified().is_none(){
            self.persist(&profile,&profile)?;
        }
        Ok(profile)
    }

    pub fn modified(&self)->Option<(std::time::SystemTime,u64)>{
        let file=fs::symlink_metadata(&self.path).ok()?;
        Some((file.modified().ok()?,file.len()))
    }
    pub fn development(&self,id:&str,item:&Install)->Result<Release>{
        let (release,stamp)=self.source(id)?;
        ensure!(stamp==item.stamp && item.release.release()?.editable_with(&release),
            "{id} requires review. Its manifest, location, or migration files changed.");
        Ok(release)
    }

    pub fn load(&self)->Result<Profile>{
        if let Some(text)=read(&self.path)? {
            let profile:Profile=serde_json::from_str(&text).context("Invalid desktop package profile")?;
            ensure!(profile.revision>0 && profile.packages.len()<=package::MAX_PACKAGES,"Invalid desktop package revision");
            return Ok(profile);
        }
        #[derive(Default,Deserialize)]
        #[serde(default,deny_unknown_fields)]
        struct Initial {profile:String,disable:Vec<String>}
        let first=match self.variant.as_deref(){
            Some(name @ ("standard"|"minimal"))=>Initial{profile:name.into(),..Initial::default()},
            _=>toml::from_str::<Initial>(&read(&self.selection)?.unwrap_or_default())?,
        };
        ensure!(matches!(first.profile.as_str(),""|"minimal"|"standard"),"Expected standard or minimal desktop profile");
        let mut packages=BTreeMap::new();
        for (id,r) in &self.bundled{
            let mut item=Install::new(r,None,false);
            item.enabled=first.profile!="minimal" && !first.disable.contains(id);
            packages.insert(id.clone(),item);
        }
        Ok(Profile{revision:1,packages})
    }
    pub fn persist(&self,previous:&Profile,next:&Profile)->Result<()>{
        let dir=self.path.parent().unwrap();
        fs::create_dir_all(dir)?;
        ensure!(dir.symlink_metadata()?.is_dir(),"Expected a local profile directory");
        let _lock=saturn_rune::package::FileLock::for_profile(&self.path).context("Another window is updating desktop packages")?;
        ensure!(self.load()?==*previous,"Desktop packages changed in another window. Refresh and retry.");
        let json=serde_json::to_vec(next)?;
        ensure!(json.len()<=MAX_LOCK as usize,"Desktop package profile exceeds 32 MiB");
        let mut file=tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(&json)?;
        file.as_file().sync_all()?;
        file.persist(&self.path)?;
        fs::File::open(dir)?.sync_all()?;
        Ok(())
    }

    pub fn source(&self,id:&str)->Result<(Release,Option<String>)>{
        if let Some(r)=self.bundled.get(id){return Ok((r.clone(),None));}
        let dir=Directory::open(&self.root,id)?;
        let stamp=dir.stamp()?;
        let release=dir.snapshot()?.release()?;
        let entry=&release.manifest.entry;
        ensure!(entry.editor.is_some()||entry.ui.is_some(),"No desktop entry");
        Ok((release,Some(stamp)))
    }

    pub fn catalog(&self,profile:Profile,generation:Generation)->Result<ClientState>{
        let mut state=ClientState{profile,generation,..Default::default()};
        // Reading an entry can parse TOML and checksum migrations. Do it on
        // the worker once, never once per card per frame.
        for (id,item) in &state.profile.packages {
            state.installed.insert(id.clone(),item.release.release()?);
        }
        state.available=self.bundled.clone();
        state.builtins=self.bundled.keys().cloned().collect();
        for name in package::entries(&self.root)?{
            let discovered=(|| ->Result<()>{
                let dir=Directory::open(&self.root,&name)?;
                if dir.is_bar()?{return Ok(());}
                let m=dir.manifest()?;
                if m.entry.all().next().is_none(){return Ok(());}
                ensure!(!state.builtins.contains(&name),"Choose a unique ID and declare a replacement");
                let release=dir.snapshot()?.release()?;
                let stamp=dir.stamp()?;
                if let Some(installed)=state.profile.packages.get(&name) {
                    ensure!(installed.stamp.as_ref()==Some(&stamp),"The package directory was replaced. Review a new installation.");
                }
                state.stamps.insert(name.clone(),stamp);
                state.available.insert(name.clone(),release);
                Ok(())
            })();
            if let Err(e)=discovered{state.errors.insert(name,format!("{e:#}"));}
        }
        Ok(state)
    }

    pub fn apply(&self,old:&Profile,change:Change)->Result<ClientState>{
        ensure!(old.revision==change.revision,"Package list changed. Review the current release.");
        let mut next=old.clone();
        let id=change.id;
        let new=match change.operation{
            Operation::Install|Operation::Develop|Operation::Update=>{
                let (r,stamp)=self.source(&id)?;
                ensure!(r.checksum==change.digest && stamp==change.stamp,
                    "Source or directory changed after review. Inspect it again.");
                let live=change.operation==Operation::Develop;
                ensure!(!live || stamp.is_some(),"Cannot hot-edit a bundled package");
                if let Some(p)=next.packages.get_mut(&id){
                    ensure!(p.stamp==stamp && !p.pinned,"Release is pinned or its folder has been replaced.");
                    p.switch(&r,live);
                }else{next.packages.insert(id.clone(),Install::new(&r,stamp,live));}
                true
            }
            Operation::Forget=>{
                ensure!(!self.bundled.contains_key(&id),"Disable a bundled extension to keep it off");
                ensure!(next.packages.remove(&id).is_some(),"Already removed");
                false
            }
            op=>{
                let item=next.packages.get_mut(&id).context("Package is not installed")?;
                match op{
                    Operation::Rollback=>{
                        let release=item.previous.as_ref().context("No previous release")?.release()?;
                        ensure!(!item.pinned && release.checksum==change.digest,"Cannot roll back this release");
                        item.switch(&release,false);
                    }
                    Operation::Pin=>{item.pinned=true;item.editable=false;}
                    Operation::Unpin=>item.pinned=false,
                    Operation::Enable=>item.enabled=true,
                    Operation::Disable=>item.enabled=false,
                    _=>unreachable!(),
                }
                false
            }
        };
        ensure!(next.packages.len()<=package::MAX_PACKAGES,"Too many desktop packages");
        next.revision=old.revision.checked_add(1).context("Invalid revision")?;
        let generation=Generation::build(&next)?;
        let result=self.catalog(next,generation)?;
        // A two-phase check protects edits made during compilation. The
        // immutable snapshot itself is the only code ever mounted.
        if new {
            let (source, stamp)=self.source(&id)?;
            ensure!(source.checksum==change.digest && stamp==change.stamp,"Source changed during activation");
        }
        self.persist(old,&result.profile)?;
        Ok(result)
    }
}
