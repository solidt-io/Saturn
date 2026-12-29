use super::*;
type Answer=Result<Arc<ClientState>,String>;

pub(super) struct Worker{
    pub tx:mpsc::SyncSender<Option<Change>>,
    pub rx:mpsc::Receiver<Answer>,
}

impl Worker {
    pub fn new(paths:paths::Paths,wake:Waker,variant:Option<String>)->Result<Self>{
        let (tx,requests)=mpsc::sync_channel(4);
        let (answers,rx)=mpsc::sync_channel(4);
        std::thread::Builder::new().name("saturn-local-plugins".into()).spawn(move||{
            let send=|answer|{if answers.send(answer).is_err(){return false;}wake();true};
            let store=match profile::Store::named(paths,variant){
                Ok(store)=>store,
                Err(e)=>{send(Err(format!("{e:#}")));return;}
            };
            let mut active=Profile::default();
            let load=||{
                let profile=store.initialize()?;
                let generation=Generation::build(&profile)?;
                store.catalog(profile,generation)
            };
            let mut watch=Watcher::default();
            let mut task=Some(None);
            let mut stamp=None;
            loop{
                if let Some(task)=task.take(){
                    let state=if let Some(change)=task{store.apply(&active,change)}else{load()};
                    match state{
                        Ok(state)=>{
                            active=state.profile.clone();
                            stamp=store.modified();
                            watch=Watcher::default();
                            if !send(Ok(Arc::new(state))){return;}
                        }
                        Err(e)=>if !send(Err(format!("{e:#}"))){return;},
                    }
                }
                match requests.recv_timeout(Duration::from_millis(220)){
                    Ok(request)=>task=Some(request),
                    Err(mpsc::RecvTimeoutError::Disconnected)=>break,
                    Err(mpsc::RecvTimeoutError::Timeout)=>{
                        let current=store.modified();
                        if current!=stamp{stamp=current;task=Some(None);continue;}
                        match watch.tick(&store,&active) {
                            Ok(None)=>{},
                            Ok(Some(state))=>{
                                active=state.profile.clone();
                                stamp=store.modified();
                                if !send(Ok(Arc::new(state))){return;}
                            }
                            Err(e)=>if !send(Err(format!("{e:#}"))){return;},
                        }
                    }
                }
            }
        })?;
        Ok(Self{tx,rx})
    }
}

/// Debounce each package independently. A compiler error in a live panel
/// must neither roll back another editor package nor cause repeated builds.
#[derive(Default)]
pub(super) struct Watcher {
    samples:BTreeMap<String,(Result<String,String>,bool)>,
    errors:BTreeMap<String,String>,
}

impl Watcher {
    pub(super) fn tick(&mut self, store:&profile::Store, active:&Profile)->Result<Option<ClientState>>{
        let mut edits=BTreeMap::new();
        let mut dirty=false;
        for (id,item) in &active.packages {
            if !item.enabled || !item.editable || item.pinned {continue;}
            let source=store.development(id,item);
            let fingerprint=source.as_ref().map(|r|r.checksum.clone()).map_err(|e|format!("{e:#}"));
            match self.samples.get_mut(id){
                Some((last,done)) if *last==fingerprint=>{
                    if *done {continue;}
                    *done=true;
                }
                _=>{
                    self.samples.insert(id.clone(),(fingerprint,false));
                    continue;
                }
            }
            dirty|=self.errors.remove(id).is_some();
            match source {
                Ok(release) if release.snapshot!=item.release=>{edits.insert(id.clone(),release);}
                Ok(_)=>{},
                Err(e)=>{
                    self.errors.insert(id.clone(),format!("{e:#}"));
                    dirty=true;
                }
            }
        }
        if edits.is_empty() && !dirty {return Ok(None);}
        let mut next=active.clone();
        for (id,r) in &edits {next.packages.get_mut(id).unwrap().release=r.snapshot.clone();}
        // Try the complete batch first so two coordinated edits can transfer
        // a component from one owner to another without intermediate flicker.
        let generation=match Generation::build(&next) {
            Ok(valid)=>valid,
            Err(error)=>{
                next=active.clone();
                let mut valid=Generation::build(active)?;
                if edits.len()==1 {
                    self.errors.insert(edits.keys().next().unwrap().clone(),format!("{error:#}"));
                } else {
                    for (id,r) in &edits{
                        next.packages.get_mut(id).unwrap().release=r.snapshot.clone();
                        match Generation::build(&next){
                            Ok(trial)=>valid=trial,
                            Err(e)=>{
                                next.packages.get_mut(id).unwrap().release=active.packages[id].release.clone();
                                self.errors.insert(id.clone(),format!("{e:#}"));
                            }
                        }
                    }
                }
                valid
            }
        };
        let changed=next!=*active;
        if changed{next.revision=active.revision.checked_add(1).context("Invalid revision")?;}
        let mut result=store.catalog(next,generation)?;
        if changed {
            for (id,release) in &edits{
                if self.errors.contains_key(id){continue;}
                let current=store.development(id,&active.packages[id])?;
                ensure!(current.checksum==release.checksum,"Newer version of {id} saved during compilation");
            }
            store.persist(active,&result.profile)?;
        }
        result.errors.extend(self.errors.clone());
        Ok(Some(result))
    }
}
