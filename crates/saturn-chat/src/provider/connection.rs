use super::*;
use crate::log::ChatLog;
use saturn_base::protocol::Tone;
use std::collections::{BTreeMap,VecDeque};

pub(super) enum Command{
    Send{id:String,p:Prompt,steer:bool},
    Interrupt,
    Compact,
    Answer{id:String,decision:ApprovalDecision,answers:Option<ChatAnswers>},
}

struct Pending {
    wire_id:String,
    questions:bool,
    submitted:bool,
}

/// Only the host holds the message body while a provider revalidates its
/// account and selected model. Follow-ups still belong to that same turn.
struct Preflight {
    id:String,
    deadline:Instant,
    messages:VecDeque<Value>,
}

pub(super) struct Connection {
    provider:Arc<Provider>,
    io:Transport,
    hooks:DriverHooks,
    ready_set:LatchSet<Result<(),String>>,
    state:Value,
    opts:DriverOpts,
    saved:PathBuf,
    opened:bool,
    approvals:BTreeMap<String,Pending>,
    last_save:Instant,
    changed:bool,
    turn:Option<String>,
    interrupt_deadline:Option<Instant>,
    preflight:Option<Preflight>,
    reuse:watch::Sender<Instant>,
}

impl Connection {
    pub fn new(provider:Arc<Provider>,io:Transport,hooks:DriverHooks,ready_set:LatchSet<Result<(),String>>,saved:PathBuf,opts:DriverOpts,reuse:watch::Sender<Instant>)->Self{
        Self{provider,io,hooks,ready_set,state:json!({}),saved,opts,opened:false,approvals:Default::default(),last_save:Instant::now(),changed:false,turn:None,interrupt_deadline:None,preflight:None,reuse}
    }

    fn log(&self)->std::sync::MutexGuard<'_,ChatLog>{
        self.hooks.log.lock().unwrap_or_else(|e|e.into_inner())
    }

    async fn save(&mut self,interrupted:bool) -> Result<()> {
        let (sid,row)={
            let l=self.log();
            (l.session_id().to_string(),history::snapshot(&l,&self.provider.id,interrupted))
        };
        let root=self.saved.clone();
        tokio::task::spawn_blocking(move||history::store(&root,&sid,row)).await??;
        self.last_save=Instant::now();
        self.changed=false;
        Ok(())
    }

    pub async fn run(&mut self,mut rx:mpsc::Receiver<Command>,mut stop:watch::Receiver<bool>)->Result<()> {
        let o=&self.opts;
        let mcp=if self.provider.info.has("mcp"){o.mcp.as_ref()}else{None};
        let open=json!({"kind":"open","access":o.access,"cwd":o.cwd,"model":o.model.as_deref().unwrap_or(""),"effort":o.effort.unwrap_or(Effort::Default),
            "session":o.ref_.as_deref().unwrap_or(""),"mcp":mcp});
        let started=Instant::now();
        self.apply(open).await?;
        loop {
            let deadline=[(!self.opened).then_some(started+Duration::from_secs(25)),self.io.deadline(),self.interrupt_deadline,self.preflight.as_ref().map(|p|p.deadline)]
                .into_iter().flatten().min();
            let ticker=self.last_save+Duration::from_secs(1);
            tokio::select!{
                biased;
                _=stop.changed()=>return Ok(()),
                _=tokio::time::sleep_until(deadline.unwrap_or(started)),if deadline.is_some()=>bail!("Provider request timed out. No prompt was retried."),
                _=tokio::time::sleep_until(ticker),if self.changed=>self.save(self.turn.is_some()).await?,
                action=rx.recv(),if self.opened=>{
                    let Some(action)=action else{return Ok(())};
                    if let Some(event)=self.command(action).await?{
                        if *stop.borrow(){return Ok(());}
                        self.apply(event).await?;
                    }
                }
                event=self.io.read()=>self.apply(event?).await?,
            }
        }
    }

    async fn command(&mut self,command:Command)->Result<Option<Value>> {
        Ok(Some(match command {
            Command::Send{id,p,steer}=>{
                if steer && self.turn.is_none(){
                    self.log().notice("The previous turn already ended. Your follow-up was not sent.",Tone::Error);
                    self.log().set_busy(false);
                    self.save(false).await?;
                    return Ok(None);
                }
                if !steer{
                    ensure!(self.turn.is_none(),"A provider turn is already running");
                    self.turn=Some(uuid::Uuid::new_v4().to_string());
                }
                self.save(true).await?;
                let images=p.images.into_iter().map(|img|json!({"path":img.path,"mime":img.media_type})).collect::<Vec<_>>();
                let event=json!({"kind":if steer{"steer"}else{"send"},"id":id,"text":p.text,"images":images});
                if let Some(check)=self.preflight.as_mut(){
                    ensure!(steer && check.messages.len()<16,"Too many follow-ups during provider verification");
                    check.messages.push_back(event);
                    return Ok(None);
                }
                if !steer && self.provider.info.has("preflight"){
                    let start=json!({"kind":"preflight","id":id,"hasImages":!images.is_empty()});
                    self.preflight=Some(Preflight{id,deadline:Instant::now()+Duration::from_secs(20),messages:VecDeque::from([event])});
                    start
                }else{event}
            }
            Command::Interrupt=>{
                ensure!(self.preflight.is_none(),"Cancelled provider verification. No prompt was sent.");
                if self.turn.is_none() || self.interrupt_deadline.is_some() {return Ok(None);}
                self.interrupt_deadline=Some(Instant::now()+Duration::from_secs(10));
                json!({"kind":"interrupt"})
            }
            Command::Compact=>{
                self.turn=Some(uuid::Uuid::new_v4().to_string());
                json!({"kind":"compact"})
            }
            Command::Answer{id,decision,answers}=>{
                let Some(pending)=self.approvals.get_mut(&id) else{return Ok(None)};
                if pending.submitted || pending.questions!=answers.is_some() && decision!=ApprovalDecision::Deny{
                    return Ok(None);
                }
                pending.submitted=true;
                json!({"kind":"answer","id":pending.wire_id,"decision":decision,"answers":answers})
            }
        }))
    }

    async fn apply(&mut self,event:Value)->Result<()> {
        if !self.provider.program.reuse_delay.is_zero(){
            self.reuse.send_replace(Instant::now()+self.provider.program.reuse_delay);
        }
        let mut events=VecDeque::from([event]);
        while let Some(event)=events.pop_front(){
        let ops=self.provider.step(&mut self.state,event)?;
        for op in ops{
            if self.preflight.is_some(){
                ensure!(!matches!(op,Operation::Item{..}|Operation::Ask{..}|Operation::Delta{..}|Operation::Finish{..}|Operation::Usage{..}),
                    "Provider output before preflight completed. No prompt was sent.");
            }
            match op{
                Operation::Prepared{id}=>{
                    let check=self.preflight.take().context("Unexpected provider preflight acknowledgement")?;
                    ensure!(check.id==id && check.deadline>Instant::now(),"Stale provider verification. No prompt was sent.");
                    events.extend(check.messages);
                }
                Operation::Error{message:text}=>bail!("{}",message(&text)),
                Operation::Ready{session,model,model_id}=>{
                    ensure!(!self.opened,"Provider opened twice");
                    if let (Some(actual), Some(wanted))=(&model_id,&self.opts.model) {
                        ensure!(wanted.is_empty() || actual==wanted,"Provider selected a different model. No prompt was sent.");
                    }
                    let remote=if self.provider.info.has("resume") {
                        let session=session.context("Missing provider session ID")?;
                        ensure!(self.opts.ref_.as_ref().is_none_or(|s|s==&session),"Provider resumed an unexpected session");
                        Some(session)
                    }else{None};
                    self.log().provider_ready(self.provider.id.clone(),remote,model_id,model);
                    self.opened=true;
                    self.ready_set.set(Ok(()));
                }
                Operation::Delta{id,text,reasoning}=>{
                    let id=self.item_id(&id)?;
                    let mut l=self.log();
                    if l.append(&id,&text).is_none(){
                        l.upsert(if reasoning{ChatItem::Reasoning{id,text}}else{ChatItem::Assistant{id,text}});
                    }
                    drop(l);
                    self.changed=true;
                }
                Operation::Item{mut item}=>{
                    let uid=self.item_id(item.id())?;
                    match &mut item{
                        ChatItem::Tool{id,images,..} if images.is_empty()=>*id=uid,
                        ChatItem::Assistant{id,..}|ChatItem::Reasoning{id,..}|ChatItem::Notice{id,..}=>*id=uid,
                        _=>bail!("A provider cannot insert user messages or refer to private images"),
                    }
                    self.log().upsert(item);
                    self.changed=true;
                }
                Operation::Ask{mut approval}=>{
                    let questions=!approval.questions.is_empty();
                    ensure!(self.turn.is_some() && self.provider.info.has(if questions{"questions"}else{"approvals"}),"Unexpected provider approval");
                    ensure!(self.approvals.len()<64 && short(&approval.id,512) && short(&approval.title,1024)
                        && approval.detail.len()<=128*1024 && approval.questions.len()<=32,"Invalid approval");
                    ensure!(!self.approvals.values().any(|a|a.wire_id==approval.id),"Provider repeated an unsettled approval");
                    // Local IDs are fresh, including on reconnect. A stale UI click cannot answer a reused ID.
                    let id=uuid::Uuid::new_v4().to_string();
                    let wire_id=std::mem::replace(&mut approval.id,id.clone());
                    self.approvals.insert(id,Pending{wire_id,questions,submitted:false});
                    self.log().ask(approval);
                    self.changed=true;
                }
                Operation::Answered{id}=>{
                    if let Some(key)=self.approvals.iter().find(|(_,a)|a.wire_id==id).map(|(k,_)|k.clone()){
                        self.approvals.remove(&key);
                        self.log().answered(&key);
                    }
                }
                Operation::Model{label}=>{
                    ensure!(short(&label,512),"Invalid model label");
                    (self.hooks.model)(label);
                }
                Operation::Usage{used}=>{
                    (self.hooks.usage)(vec![used]);
                }
                Operation::Limits{windows,overage_enabled}=>{
                    self.log().provider_limits(self.provider.id.clone(),windows,overage_enabled);
                }
                Operation::Context{used,limit}=>self.log().context(used,limit,false),
                Operation::Notice{message:text}=>{
                    self.log().notice(&message(&text),Tone::Info);
                    self.changed=true;
                }
                Operation::Finish{error}=>{
                    ensure!(self.turn.take().is_some(),"Provider finished without a turn");
                    self.interrupt_deadline=None;
                    self.approvals.clear();
                    if let Some(e)=error{self.log().notice(&message(&e),Tone::Error);}
                    self.save(false).await?;
                    self.log().set_busy(false);
                }
                op=>self.io.write(op).await?,
            }
        }
        }
        Ok(())
    }

    fn item_id(&self,id:&str)->Result<String>{
        ensure!(short(id,512),"Invalid provider item ID");
        Ok(format!("{}-{id}",self.turn.as_ref().context("Provider output outside a turn")?))
    }

    pub async fn close(mut self,error:Option<String>){
        self.ready_set.set(Err(error.clone().unwrap_or_else(||"Provider stopped".into())));
        if let Some(e)=&error{
            self.log().notice(e,Tone::Error);
        } else if !self.opened && self.log().busy {
            self.log().notice("Provider stopped before it could deliver your message.",Tone::Info);
        }
        let interrupted=self.turn.is_some();
        if let Err(e)=self.save(interrupted).await {
            self.log().notice(&format!("Could not store the provider transcript: {e}"),Tone::Error);
        }
        self.log().set_busy(false);
        self.io.close().await;
        (self.hooks.exit)(None);
    }
}
