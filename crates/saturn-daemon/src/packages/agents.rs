//! Agent packages are a separate trust decision. Inspecting a package and
//! composing a generation compile translators but never launch a program.
use super::*;
use saturn_base::config::Config;
use saturn_base::protocol::{AgentDef,ChatDriver,ProviderInfo,Session};
use saturn_chat::provider::{Provider as Agent,Program};
use saturn_rune::provider::{Adapter,Framing};

/// Resolve only the daemon's absolute PATH entries at review time. Binding the
/// resulting canonical path prevents a later PATH or project directory switch.
pub(super) fn program(name:&str)->Result<PathBuf>{
    let path=std::env::var("PATH").unwrap_or_default();
    let system=path.split(':').filter(|s|Path::new(s).is_absolute()).collect::<Vec<_>>().join(":");
    saturn_base::agents::which(name,Some(&system)).and_then(|p|p.canonicalize().ok())
        .with_context(||format!("Install {name} on this machine and make it available on the daemon's PATH before enabling this provider"))
}

/// Enforce the same minimal protocol contract at installation and in the
/// author's offline harness. Neither path opens a real workspace or process.
fn verify_defaults(adapter:&Adapter,spec:&saturn_rune::provider::Spec,file:&str)->Result<usize>{
    let mut defaults=vec![json!({"kind":"open","access":"ask","cwd":"/sample","model":"","effort":"default","session":"","mcp":null})];
    if spec.has("models"){defaults.push(json!({"kind":"probe","cwd":"/sample","refresh":true}));}
    for event in &defaults {
        let kind=event["kind"].as_str().unwrap();
        let (_,ops)=adapter.step(json!({}),event.clone()).with_context(||format!("{file} · {kind}"))?;
        ensure!(!ops.is_empty(),"Provider returned nothing for {kind}");
        saturn_chat::provider::validate_operations(ops,spec.framing==Framing::Jsonrpc,&spec.capabilities,kind)
            .with_context(||format!("{file} · {kind}"))?;
    }
    Ok(defaults.len())
}

pub(super) fn compile(release:&Release,install:&Install)->Result<Option<Agent>> {
    let m=&release.manifest;
    let Some(spec)=&m.provider else {return Ok(None)};
    ensure!(!install.editable,"Provider packages need a reviewed snapshot");
    ensure!(!saturn_base::config::default_agents().iter().any(|a|a.name==m.id),"The agent name {} is reserved",m.id);
    let path=install.executable.clone().context("Review the provider executable before activating the package")?;
    let file=m.entry.provider.as_deref().context("No provider entry point")?;
    let adapter=Adapter::compile(file,release.file(file)?).with_context(||format!("{} · {file}",m.id))?;
    verify_defaults(&adapter,spec,file).with_context(||format!("{} · invalid provider startup",m.id))?;
    let revision = package::digest(serde_json::to_vec(&(&install.identity,release.daemon_checksum(),&path))?);
    let info=ProviderInfo{revision,label:m.name.clone(),version:m.version.clone(),capabilities:spec.capabilities.clone(),message:None,labels:Default::default(),images:Default::default()};
    Ok(Some(Agent::new(m.id.clone(),info,install.identity.clone(),Program{
        reuse_delay:std::time::Duration::from_millis(u64::from(spec.reuse_delay_ms.unwrap_or_default())),
        name:spec.program.clone(),executable:path,args:spec.args.clone(),env:spec.env.clone(),json_rpc:spec.framing==Framing::Jsonrpc},
        Arc::new(move|state,event|adapter.step(state,event)))))
}

impl Packages{
    pub(crate) fn add_agents(&self,cfg:&mut Config){
        let state=self.current();
        for (name,agent) in &state.generation.agents{
            if cfg.disabled_agents.contains(name) || cfg.agents.iter().any(|a|a.name==*name) {continue;}
            cfg.agents.push(AgentDef{
                name:name.clone(),run:agent.program.executable.display().to_string(),provider:Some(agent.info.clone()),
                chat:Some(ChatDriver::Provider),efforts:Default::default(),models:vec![],installed:None,acp:None,resume:None,home:None,
            });
        }
    }

    pub(crate) fn cached_agents(&self,agents:&mut [AgentDef]) {
        let state=self.current();
        for agent in agents {
            if let Some(p)=state.generation.agents.get(&agent.name) {p.describe_cached(agent);}
        }
    }

    pub(crate) async fn describe_agents(&self,agents:&mut [AgentDef],refresh:bool){
        use futures_util::{stream,StreamExt};
        let state=self.current();
        let until=tokio::time::Instant::now()+std::time::Duration::from_secs(14);
        stream::iter(agents.iter_mut().filter(|a|a.provider.is_some()))
            .for_each_concurrent(4,|agent| {
                let provider=state.generation.agents.get(&agent.name).cloned();
                async move{
                    if let Some(p)=provider{
                        if tokio::time::timeout_at(until,p.describe(agent,refresh)).await.is_err() {
                            p.describe_cached(agent);
                            if let Some(info)=&mut agent.provider {info.message=Some("Discovery timed out. Refresh models to retry.".to_owned());}
                        }
                    } else {agent.installed=Some(false);}
                }
            }).await;
    }
}

impl Core {
    pub(crate) fn provider_by_name(&self,name:&str)->Result<Arc<Agent>>{
        let state=self.packages.current();
        let p=state.generation.agents.get(name)
            .with_context(||format!("Enable the {name} provider package to start a connection"))?;
        let cfg=self.config();
        ensure!(cfg.agents.iter().any(|a|a.name==name && a.chat==Some(ChatDriver::Provider)),
            "The {name} provider is disabled or shadowed by agent configuration");
        Ok(p.clone())
    }
    pub(crate) fn chat_provider(&self,s:&Session)->Result<Arc<Agent>>{
        ensure!(s.driver==Some(ChatDriver::Provider),"Not a provider session");
        let agent=self.provider_by_name(s.agent.as_deref().context("No provider name")?)?;
        self.bind_provider(&s.id,&agent)?;
        Ok(agent)
    }

    /// The public name can be reused by an unrelated package after uninstall.
    /// A later installation must never inherit another installation's sessions.
    pub(crate) fn bind_provider(&self,sid:&str,agent:&Agent)->Result<()> {
        let key=format!("provider-owner:{sid}:{}",agent.id);
        if self.store.get(&key).is_none(){
            self.store.set(&key,&agent.installation);
        }
        ensure!(self.store.get(&key).as_deref()==Some(agent.installation.as_str()),
            "This chat belongs to another installation of {}. Reconnect its original installation, or start a new chat.",agent.id);
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Check {
    pub id:String,
    #[serde(default)]
    cases:Vec<Case>,
}
#[derive(Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
struct Case {
    event: Value,
    expect: Vec<Value>,
}

/// Contract tests take data only. Keep the executable and real session data
/// out of the VM, even for an installed package.
pub(super) fn check(release:&Release,source:&str,request:&Check)->Result<Value>{
    let manifest=&release.manifest;
    ensure!(request.cases.len()<=128 && serde_json::to_vec(&request.cases)?.len()<=65536,
        "Expected at most 128 test events in 64 KiB");
    let spec=manifest.provider.as_ref().context("This package has no provider")?;
    let file=manifest.entry.provider.as_deref().context("No provider entry point")?;
    let adapter=Adapter::compile(file,release.file(file)?)?;
    let check=|ops,kind|saturn_chat::provider::validate_operations(ops,spec.framing==Framing::Jsonrpc,&spec.capabilities,kind);
    let events=verify_defaults(&adapter,spec,file)?;
    let mut state=json!({});
    for (i,case) in request.cases.iter().enumerate(){
        let n=i+1;
        let kind=case.event["kind"].as_str().with_context(||format!("Test {n} has no event kind"))?;
        if matches!(kind,"open"|"probe"){state=json!({});}
        let (next,ops)=adapter.step(state,case.event.clone()).with_context(||format!("{file} · test {n}"))?;
        ensure!(ops==case.expect,"Test {n} failed. Output differed from the expected operations.");
        check(ops,kind).with_context(||format!("{file} · test {n}"))?;
        state=next;
    }
    let executable=program(&spec.program).ok();
    Ok(json!({"id":manifest.id,"version":manifest.version,"source":source,"checksum":release.checksum,
        "program":spec.program,"executable":executable,"framing":spec.framing,
        "capabilities":spec.capabilities,"events":events,"cases":request.cases.len(),"launched":false}))
}
