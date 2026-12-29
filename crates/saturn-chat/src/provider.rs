//! Public chat bridge. The application owns the process, approvals and timeline.
//! A versioned translator maps events to operations on that one connection.
use crate::driver::{Driver, DriverHooks, DriverOpts, Done, LatchSet, Prompt, Ready,latch};
use crate::log::Items;
use anyhow::{Context, Result, bail, ensure};
use saturn_base::protocol::{
    Access, AgentDef, ApprovalDecision, ChatAnswers, ChatApproval, ChatItem, Effort, ProviderInfo, TokenUse, UsageWindow,
};
use serde::Deserialize;
use serde_json::{Value,json};
use std::path::{Path,PathBuf};
use std::sync::{Arc,atomic::{AtomicBool,Ordering}};
use std::time::Duration;
use tokio::sync::{mpsc,watch,Mutex};
use tokio::time::{Instant,timeout};
use transport::Transport;
use connection::{Command,Connection};
mod connection;
pub(crate) mod history;
mod transport;

pub type Translate=dyn Fn(Value,Value)->Result<(Value,Vec<Value>)>+Send+Sync;

pub struct Program {
    pub name:String,
    pub executable:PathBuf,
    pub args:Vec<String>,
    pub env:Vec<String>,
    pub json_rpc:bool,
    pub reuse_delay:Duration,
}

pub struct Provider {
    pub id:String,
    pub info:ProviderInfo,
    pub installation:String,
    pub program:Program,
    pub translator:Arc<Translate>,
    cache:Mutex<Option<(Instant,Catalog)>>,
}

impl std::fmt::Debug for Provider {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{
        f.debug_struct("Provider").field("id",&self.id).field("program",&self.program.executable).finish_non_exhaustive()
    }
}

#[derive(Clone,Debug,Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    id:String,
    #[serde(default)]
    label:String,
    images:Option<bool>,
    #[serde(default)]
    efforts:Vec<String>,
}
#[derive(Clone,Debug,Default)]
struct Catalog {
    models:Vec<Model>,
    message:Option<String>,
}

#[derive(Debug,Deserialize)]
#[serde(tag="kind",rename_all="camelCase",deny_unknown_fields)]
enum Operation {
    Call { key:String, method:String, #[serde(default)] params:Value },
    Notify {method:String, #[serde(default)] params:Value},
    Respond {id:String,result:Value},
    Reject {id:String},
    Write{message:Value},
    Catalog {models:Vec<Model>,message:Option<String>},
    Ready {session:Option<String>,model:Option<String>,#[serde(rename="modelId")] model_id:Option<String>},
    Prepared {id:String},
    Delta {id:String,text:String, #[serde(default)] reasoning:bool},
    Item {item:ChatItem},
    Ask {approval:ChatApproval},
    Answered {id:String},
    Model {label:String},
    Usage {used:TokenUse},
    Limits {
        #[serde(deserialize_with="read_windows")]
        windows:Vec<UsageWindow>,
        #[serde(rename="overageEnabled")]
        overage_enabled:Option<bool>,
    },
    Context {used:Option<u64>,limit:Option<u64>},
    Finish {error:Option<String>},
    Error {message:String},
    Notice {message:String},
}

/// Run the wire and operation checks used for a real connection without
/// resolving credentials, opening a project or launching an executable.
pub fn validate_operations(ops:Vec<Value>,rpc:bool,capabilities:&[String],event:&str)->Result<()> {
    for op in decode(ops,rpc,capabilities)? {
        let wire=matches!(op,Operation::Call{..}|Operation::Notify{..}|Operation::Write{..}|Operation::Error{..});
        match event {
            "open" => ensure!(wire || matches!(op,Operation::Ready{..}|Operation::Notice{..}|Operation::Model{..}|Operation::Limits{..}),"Unexpected operation while opening a provider"),
            "preflight" => ensure!(wire || matches!(op,Operation::Prepared{..}|Operation::Notice{..}|Operation::Limits{..}),"Unexpected operation during provider preflight"),
            "probe" => ensure!(wire || matches!(op,Operation::Catalog{..}),"Unexpected operation while probing a provider"),
            _ => (),
        }
    }
    Ok(())
}

fn decode(ops:Vec<Value>,rpc:bool,capabilities:&[String])->Result<Vec<Operation>> {
    let ops=ops.into_iter().map(serde_json::from_value).collect::<std::result::Result<Vec<Operation>,_>>()
        .context("Invalid provider operation")?;
    let has=|cap:&str|capabilities.iter().any(|c|c==cap);
    for op in &ops {
        match op {
            Operation::Write{..}=>ensure!(!rpc,"write requires JSON lines framing"),
            Operation::Call{method,..}|Operation::Notify{method,..}=>ensure!(rpc && short(method,256),"Expected a JSON-RPC method"),
            Operation::Respond{..}|Operation::Reject{..}=>ensure!(rpc,"Server responses require JSON-RPC framing"),
            Operation::Catalog{models,..}=>{
                let mut ids=std::collections::BTreeSet::new();
                ensure!(has("models") && models.len()<=512 && models.iter().all(|m|short(&m.id,256)&&ids.insert(&m.id)&& (m.label.is_empty() || short(&m.label,256)) && m.efforts.len()<=32 && m.efforts.iter().all(|level|short(level,64))),"Invalid provider model list");
            },
            Operation::Prepared{id}=>ensure!(has("preflight") && short(id,128),"Unexpected or malformed provider preflight"),
            Operation::Ready {session,model,model_id} => {
                if has("resume") { ensure!(session.as_deref().is_some_and(|id|short(id,512)),"Missing provider session ID"); }
                ensure!(model.as_deref().is_none_or(|s|short(s,512)) && model_id.as_deref().is_none_or(|id|short(id,256)),"Invalid provider model");
            },
            Operation::Ask{approval}=>ensure!(has(if approval.questions.is_empty(){"approvals"}else{"questions"}),"Provider has not declared support for this question or approval"),
            Operation::Item{item}=>match item {
                ChatItem::Assistant{..}|ChatItem::Reasoning{..}|ChatItem::Notice{..}=>(),
                ChatItem::Tool{images,..} if images.is_empty()=>(),
                _=>bail!("A provider cannot insert user messages or refer to private images"),
            },
            Operation::Limits{windows,..}=>{
                ensure!(has("usage"),"Provider has not declared usage support");
                    // A subscription can go beyond its included quota.
                    ensure!(windows.len()<=16 && windows.iter().all(|w|short(&w.label,128) && w.used.is_finite() && w.used>=0.0),"Invalid usage windows");
            }
            Operation::Usage{used}=>{
                ensure!(has("usage") && used.cost.is_none_or(|c|c.is_finite() && c>=0.0)
                        && used.model.as_ref().is_none_or(|m|short(m,256))
                        && [used.input,used.output,used.cache_read,used.cache_write].iter().all(|n|*n<=u32::MAX as u64),"Invalid usage report");
            }
            _=>(),
        }
    }
    Ok(ops)
}

fn read_windows<'de,D:serde::Deserializer<'de>>(d:D)->Result<Vec<UsageWindow>,D::Error>{
    let mut list=Vec::<Value>::deserialize(d)?;
    for v in &mut list{
        if let Some(t)=v["resetsAt"].as_str(){
            v["resetsAt"]=chrono::DateTime::parse_from_rfc3339(t).map(|d|json!(d.timestamp_millis())).map_err(serde::de::Error::custom)?;
        }
    }
    serde_json::from_value(Value::Array(list)).map_err(serde::de::Error::custom)
}

fn short(text:&str,limit:usize)->bool{
    !text.trim().is_empty() && text.len()<=limit && !text.chars().any(char::is_control)
}
fn message(text:&str)->String{
    text.chars().filter(|c| !c.is_control() || *c=='\n').take(1024).collect()
}

impl Provider {
    pub fn new(id:String,info:ProviderInfo,installation:String,program:Program,translator:Arc<Translate>)->Self{
        Self{id,info,installation,program,translator,cache:Mutex::new(None)}
    }
    pub fn check_program(&self)->Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let path=&self.program.executable;
        ensure!(path.is_absolute() && path.canonicalize().is_ok_and(|p|p==*path)
            && path.metadata().is_ok_and(|m|m.is_file() && m.permissions().mode()&0o111 != 0),
            "The reviewed executable for {} is no longer available. Review the package again.",self.id);
        Ok(())
    }
    pub fn validate(&self,access:Access,effort:Option<Effort>,images:bool)->Result<()>{
        self.check_program()?;
        ensure!(access != Access::Readonly,"This provider does not implement read-only chat");
        ensure!(access == Access::Ask || self.info.has(access.as_str()),"{} does not support {} access. Select Ask first.",self.id,access.as_str());
        ensure!(effort.is_none_or(|e|e==Effort::Default) || self.info.has("effort"),"This provider has no effort setting");
        ensure!(!images || self.info.has("images"),"This provider cannot receive images");
        Ok(())
    }
    fn step(&self,state:&mut Value,event:Value)->Result<Vec<Operation>> {
        let (next,ops)=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||(self.translator)(state.take(),event)))
            .map_err(|_|anyhow::anyhow!("Provider adapter stopped"))??;
        let operations=decode(ops,self.program.json_rpc,&self.info.capabilities)?;
        *state=next;
        Ok(operations)
    }
    async fn probe(&self,refresh:bool)->Result<Catalog>{
        let mut io=Transport::spawn(self)?;
        let result=timeout(Duration::from_secs(12),async {
            let mut state=json!({});
            let mut input=json!({"kind":"probe","cwd":std::env::var("HOME").unwrap_or_default(),"refresh":refresh});
            for _ in 0..128 {
                for op in self.step(&mut state,input)? {
                    match op {
                        Operation::Error{message:text}=>bail!("{}",message(&text)),
                        Operation::Catalog{models,message:note}=>{
                            return Ok(Catalog{models,message:note.map(|s|message(&s))});
                        }
                        op=>io.write(op).await?,
                    }
                }
                input=io.read().await?;
            }
            bail!("Too many messages during model discovery")
        }).await;
        io.close().await;
        result.context("Provider discovery timed out")?
    }

    /// The caller can force a refresh from the model picker. Discovery failures
    /// stay with this provider, never taking the rest of the picker offline.
    pub async fn describe(&self,def:&mut AgentDef,refresh:bool){
        let Some(info)=def.provider.as_mut() else { return };
        def.installed=Some(self.check_program().is_ok());
        if def.installed!=Some(true) {
            info.message=Some("The approved executable is missing. Review this package again.".into());
            return;
        }
        if !self.info.has("models"){return;}
        let started=Instant::now();
        let mut cache=self.cache.lock().await;
        if cache.as_ref().is_none_or(|(at,c)| {
            (refresh && started>*at) || at.elapsed()>Duration::from_secs(if c.models.is_empty(){20}else{300})
        }){
            let found=self.probe(refresh).await.unwrap_or_else(|e|Catalog{models:vec![],message:Some(message(&format!("{e:#}")))});
            *cache=Some((Instant::now(),found));
        }
        Self::apply_catalog(def,&cache.as_ref().unwrap().1);
    }

    pub fn describe_cached(&self,def:&mut AgentDef){
        if let Ok(cache)=self.cache.try_lock() && let Some((at,c))=&*cache &&
            at.elapsed()<Duration::from_secs(300) {
            Self::apply_catalog(def,c);
        }
    }

    fn apply_catalog(def:&mut AgentDef,c:&Catalog) {
        let Some(info)=def.provider.as_mut() else { return };
        info.message=c.message.clone();
        for m in &c.models {
            def.models.push(m.id.clone());
            if let Some(images)=m.images{info.images.insert(m.id.clone(),images && info.has("images"));}
            if !m.label.is_empty(){info.labels.insert(m.id.clone(),m.label.clone());}
            let efforts:Vec<_>=m.efforts.iter().filter_map(|s|Effort::parse(s)).filter(|e|*e!=Effort::Default).collect();
            if !efforts.is_empty() && info.has("effort"){def.efforts.insert(m.id.clone(),efforts);}
        }
    }
}

pub struct ProviderDriver {
    provider:Arc<Provider>,
    tx:mpsc::Sender<Command>,
    stop:watch::Sender<bool>,
    ready:Ready,
    done:Done,
    live:Arc<AtomicBool>,
    reuse_after:watch::Receiver<Instant>,
    hooks:DriverHooks,
    pid:Option<u32>,
}

impl ProviderDriver{
    pub(crate) fn start(provider:Arc<Provider>,opts:DriverOpts,hooks:DriverHooks,saved:&Path)->Result<Self>{
        provider.validate(opts.access,opts.effort,false)?;
        ensure!(!opts.plan,"Plan mode is not available for this provider");
        ensure!(opts.ref_.is_none() || provider.info.has("resume"),"This provider does not support resuming a session");
        let io=Transport::spawn(&provider)?;
        let (ready_set,ready)=latch();
        let (done_set,done)=latch();
        let (tx,rx)=mpsc::channel(24);
        let (stop,stopping)=watch::channel(false);
        let live=Arc::new(AtomicBool::new(true));
        let (reuse,reuse_after)=watch::channel(Instant::now());
        let driver=Self{provider:provider.clone(),tx,stop,ready,done,live:live.clone(),reuse_after,hooks:hooks.clone(),pid:io.pid()};
        let mut connection=Connection::new(provider,io,hooks,ready_set,saved.to_owned(),opts,reuse);
        tokio::spawn(async move {
            let error=connection.run(rx,stopping).await.err().map(|e|message(&format!("{e:#}")));
            live.store(false,Ordering::Release);
            connection.close(error).await;
            done_set.set(());
        });
        Ok(driver)
    }
    fn enqueue(&self,command:Command)->Result<()> {
        ensure!(self.alive(),"The provider is stopping. No message was sent.");
        self.tx.try_send(command).map_err(|_|anyhow::anyhow!("The provider queue is full or the process has stopped"))
    }
    fn respond(&self,command:Command){
        if self.enqueue(command).is_err(){self.stop();}
    }
}

impl Driver for ProviderDriver {
    fn provider_revision(&self)->Option<&str> {Some(&self.provider.info.revision)}
    // A provider can have a process-local account cache. A quick new
    // turn can resume in a fresh process without waiting for it to age.
    fn reusable(&self)->bool {Instant::now() >= *self.reuse_after.borrow()}
    fn ready(&self)->Ready {self.ready.clone()}
    fn done(&self)->Done {self.done.clone()}
    fn send(&self,p:Prompt)->Result<()> {
        ensure!(p.images.is_empty() || self.provider.info.has("images"),"This provider cannot receive images");
        let mut log=self.hooks.log.lock().unwrap_or_else(|e|e.into_inner());
        let steer=log.busy;
        ensure!(!steer || self.provider.info.has("steer"),"Wait until this turn finishes. This provider cannot steer an active turn.");
        let id=format!("user-{}",uuid::Uuid::new_v4());
        let item=crate::driver::user_item(&id,&p);
        self.enqueue(Command::Send{id,p,steer})?;
        log.upsert(item);
        log.set_busy(true);
        Ok(())
    }
    fn compact(&self)->Result<()> {
        ensure!(self.provider.info.has("compact"),"This provider cannot compact a session");
        let mut log=self.hooks.log.lock().unwrap_or_else(|e|e.into_inner());
        ensure!(!log.busy,"Wait for the current turn to finish");
        self.enqueue(Command::Compact)?;
        log.set_busy(true);
        Ok(())
    }
    fn interrupt(&self){
        if !self.hooks.log.lock().unwrap_or_else(|e|e.into_inner()).busy {return;}
        // No wire turn exists while the CLI is still signing in. Kill the
        // connection instead of putting cancellation behind the first send.
        if self.ready.get()!=Some(Ok(())) || !self.provider.info.has("interrupt"){
            self.stop();
        } else {
            self.respond(Command::Interrupt);
        }
    }
    fn approve(&self,id:&str,decision:ApprovalDecision){
        self.respond(Command::Answer{id:id.to_owned(),decision,answers:None});
    }
    fn answer(&self,id:&str,answers:ChatAnswers){
        self.respond(Command::Answer{id:id.to_owned(),decision:ApprovalDecision::Allow,answers:Some(answers)});
    }
    fn stop(&self){self.stop.send_replace(true);}
    fn alive(&self)->bool { self.live.load(Ordering::Acquire) && !*self.stop.borrow() }
    fn pid(&self)->Option<u32> { self.pid }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn offline_checker_and_live_driver_accept_only_declared_typed_budget_snapshots(){
        let check=|row|validate_operations(vec![row],true,&["usage".into()],"preflight");
        for flag in [json!(true),json!(false),Value::Null]{
            let report=json!({"kind":"limits","overageEnabled":flag,"windows":[{"label":"month","used":102.5,"resetsAt":"2030-01-03T22:45:00Z"}]});
            assert!(check(report.clone()).is_ok());
            assert!(validate_operations(vec![report],true,&[],"preflight").is_err());
        }
        assert!(check(json!({"kind":"limits","windows":[]})).is_ok());
        assert!(check(json!({"kind":"limits","windows":[],"overageEnabled":"false"})).is_err());
        for window in [json!({"label":"","used":1}),json!({"label":"week","used":-1}),
            json!({"label":"week","used":0,"resetsAt":"never"})]{
            assert!(check(json!({"kind":"limits","windows":[window]})).is_err());
        }
        assert!(check(json!({"kind":"limits","windows":vec![json!({"label":"week","used":1});17]})).is_err());
    }
}
