//! Public package and chat RPCs only. These tests run a real JSON-lines child
//! (cat) in a private installation. They require no account or model CLI.
use anyhow::{Context,Result};
use saturn_base::paths::{Paths,ensure_dirs};
use saturn_daemon::{core::Core,server::{start_daemon,start_daemon_with_options}};
use serde_json::{Value,json};
use std::{fs,path::PathBuf,sync::Arc,time::Duration};

struct Home {
    _temp: tempfile::TempDir,
    paths: Paths,
    project: PathBuf,
    package: PathBuf,
}
const ID:&str="my.echo";

impl Home {
    fn new()->Result<Self>{
        let dir=tempfile::tempdir()?;
        let root=dir.path();
        let paths=Paths{config:root.join("config"),data:root.join("data"),state:root.join("state")};
        ensure_dirs(&paths)?;
        let project=root.join("project");
        fs::create_dir(&project)?;
        let package=saturn_tools::starter::create(&paths.config,ID,"provider")?;
        Ok(Self{_temp:dir,paths,project,package})
    }
    async fn start(&self,c:&Arc<Core>,prompt:&str)->Result<Value>{
        let project=c.clone().handle("projects.add",json!({"paths":[self.project],"name":"demo"})).await?;
        let session=c.clone().handle("compose.start",json!({"projectId":project["id"],"agent":ID,
            "model":"echo","access":"ask","view":"chat","worktree":false,"prompt":prompt})).await?;
        assert_eq!(session["driver"],"provider");
        Ok(session["id"].clone())
    }
}
async fn change(c:&Arc<Core>,mut args:Value)->Result<Value>{
    args["id"]=json!(ID);
    let summary=c.clone().handle("packages.preview",args.clone()).await?;
    assert!(summary["approval"].is_string());
    args["approval"]=summary["approval"].clone();
    c.clone().handle("packages.apply",args).await
}

async fn wait_for(c:&Arc<Core>,sid:&Value,check:impl Fn(&Value)->bool)->Result<Value>{
    let mut last=Value::Null;
    for _ in 0..250{
        last=c.clone().handle("chat.get",json!({"id":sid})).await?;
        if check(&last){return Ok(last);}
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    anyhow::bail!("Timed out waiting for {sid} in {last}")
}

fn ended(v:&Value,text:&str)->bool{
    v["busy"]==false && v["items"].as_array().is_some_and(|items|items.iter().any(|i|i["kind"]=="assistant" && i["text"]==text))
}

#[tokio::test]
async fn local_provider_works_in_threads_and_headless_delegation_and_is_bound_to_its_installation()->Result<()>{
    let f=Home::new()?;
    let daemon=start_daemon(f.paths.clone(),"127.0.0.1",0).await?;
    let c=&daemon.core;
    let cases:Value=serde_json::from_str(include_str!("../../../examples/rune/provider-tests/line-chat.json"))?;
    let request=json!({"id":ID,"cases":cases});
    let checked=c.clone().handle("packages.checkProvider",request.clone()).await?;
    assert_eq!(checked["cases"],4);
    assert_eq!(checked["launched"],false);
    assert_eq!(checked["source"],"local");
    let mut wrong=request;
    wrong["cases"][1]["expect"]=json!([]);
    assert!(c.clone().handle("packages.checkProvider",wrong).await.unwrap_err().to_string().contains("Test 2"));
    let available=c.clone().handle("agents.list",json!({"metadataOnly":true})).await?;
    assert!(!available.as_array().unwrap().iter().any(|a|a["name"]==ID));
    assert!(change(c,json!({"op":"install","editable":true})).await.is_err());
    let summary=change(c,json!({"op":"install"})).await?;
    assert_eq!(PathBuf::from(summary["executable"].as_str().unwrap()),saturn_base::agents::which("cat",None).unwrap().canonicalize()?);
    let entry=c.clone().handle("agents.list",json!({"refresh":true})).await?;
    let agent=entry.as_array().unwrap().iter().find(|r|r["name"]==ID).context("enabled agent")?;
    assert_eq!(agent["models"],json!(["echo"]));
    assert_eq!(agent["provider"]["labels"]["echo"],"Offline echo");
    let sid=f.start(c,"My first turn").await?;
    let old=wait_for(c,&sid,|s|ended(s,"My first turn")).await?;
    let target=saturn_base::protocol::ChatTarget::from(&c.session(sid.as_str().unwrap())?);
    let mut stale=json!(target);
    stale["model"]=json!("another model");
    for method in ["chat.send","chat.plan"]{
        let error=c.clone().handle(method,json!({"id":sid,"text":"wrong model","expectedTarget":stale,"upload":"unused"})).await.unwrap_err();
        assert!(error.to_string().contains("Chat settings changed"),"{error:#}");
    }
    assert_eq!(c.clone().handle("chat.get",json!({"id":sid})).await?["items"],old["items"]);
    let task=c.clone().handle("tasks.start",json!({"parent":sid,"prompt":"delegated","agent":ID,"model":"echo"})).await?;
    let result=c.clone().handle("tasks.get",json!({"id":task["id"],"wait":5})).await?;
    assert_eq!(result["status"],"done","{result}");
    assert_eq!(result["result"],"delegated");
    let catalog=c.clone().handle("packages.list",json!({})).await?;
    let current=catalog["packages"].as_array().unwrap().iter().find(|r|r["id"]==ID).unwrap();
    let identity=&current["identity"];
    change(c,json!({"op":"uninstall"})).await?;
    assert!(c.clone().handle("chat.send",json!({"id":sid,"text":"blocked"})).await.is_err());
    change(c,json!({"op":"install"})).await?;
    let refused=c.clone().handle("chat.send",json!({"id":sid,"text":"must not reach the new installation"})).await.unwrap_err();
    assert!(refused.to_string().contains("another installation"),"{refused}");
    change(c,json!({"op":"uninstall"})).await?;
    daemon.close().await;

    let safe=start_daemon_with_options(f.paths.clone(),"127.0.0.1",0,true).await?;
    let c=&safe.core;
    let index=c.clone().handle("chat.cacheIndex",json!({"includeSaved":true})).await?;
    assert!(index[1].as_array().unwrap().contains(&sid));
    assert!(c.clone().handle("chat.cached",json!({"id":sid})).await?.is_null());
    let saved=c.clone().handle("chat.cached",json!({"id":sid,"includeSaved":true})).await?;
    assert_eq!(saved["items"],old["items"]);
    assert_eq!(c.clone().handle("chat.get",json!({"id":sid})).await?["items"],old["items"]);
    assert!(c.clone().handle("packages.checkProvider",json!({"id":ID})).await.is_err());
    assert!(c.clone().handle("chat.send",json!({"id":sid,"text":"blocked"})).await.is_err());
    safe.close().await;

    let reopened=start_daemon(f.paths.clone(),"127.0.0.1",0).await?;
    let c=&reopened.core;
    change(c,json!({"op":"install","reconnect":identity})).await?;
    c.clone().handle("chat.send",json!({"id":sid,"text":"restored","expectedTarget":target})).await?;
    let resumed=wait_for(c,&sid,|s|ended(s,"restored")).await?;
    assert!(ended(&resumed,"My first turn"));
    assert_eq!(resumed["items"].as_array().unwrap().len(),4);
    reopened.close().await;
    Ok(())
}

#[tokio::test]
async fn changing_the_package_during_approval_keeps_the_old_turn_and_replaces_the_next_connection()->Result<()> {
    let f=Home::new()?;
    let manifest=f.package.join("plugin.toml");
    fs::write(&manifest,fs::read_to_string(&manifest)?.replace("[\"models\"]","[\"approvals\", \"interrupt\"]"))?;
    let file=f.package.join("provider.rn");
    let first=r#"
    pub fn step(s,e){
        let rows=[];
        match e.kind {
            "open" => rows.push(#{kind:"ready"}),
            "send" => rows.push(#{kind:"write",message:#{text:e.text}}),
            "message" => {
                if e.message.text=="malformed" {
                    rows.push(#{kind:"item",item:#{kind:"user",id:"u",text:"forged"}});
                } else {
                    rows.push(#{kind:"delta",id:"reply",text:"old "});
                    rows.push(#{kind:"ask",approval:#{id:"reused",title:"Continue?",detail:e.message.text}});
                }
            },
            "answer" => {
                rows.push(#{kind:"answered",id:e.id});
                rows.push(#{kind:"delta",id:"reply",text:e.decision});
                rows.push(#{kind:"finish"});
            },
            "interrupt" => rows.push(#{kind:"finish"}),
            _ => (),
        };
        [s,rows]
    }"#;
    fs::write(&file,first)?;
    let daemon=start_daemon(f.paths.clone(),"127.0.0.1",0).await?;
    let c=&daemon.core;
    change(c,json!({"op":"install"})).await?;
    let sid=f.start(c,"pending").await?;
    let question=|s:&Value|s["approvals"][0]["id"].is_string();
    let pending=wait_for(c,&sid,question).await?;
    let original=&pending["approvals"][0]["id"];
    assert_ne!(original,"reused");
    let second=first.replace("old ","new ");
    fs::write(&file,&second)?;
    change(c,json!({"op":"upgrade"})).await?;
    c.clone().handle("chat.approve",json!({"id":sid,"approval":original,"decision":"allow"})).await?;
    wait_for(c,&sid,|s|ended(s,"old allow")).await?;
    let send=|text:&str|c.clone().handle("chat.send",json!({"id":sid,"text":text}));
    send("second").await?;
    let next=wait_for(c,&sid,question).await?;
    let approval=&next["approvals"][0]["id"];
    assert_ne!(original,approval);
    assert!(next["items"].as_array().unwrap().iter().any(|item|item["text"]=="new "));
    c.clone().handle("chat.approve",json!({"id":sid,"approval":original,"decision":"allow"})).await?;
    assert_eq!(c.clone().handle("chat.get",json!({"id":sid})).await?["approvals"],next["approvals"]);
    fs::write(&file,"pub fn step(s,e){ nope(")?;
    assert!(change(c,json!({"op":"upgrade"})).await.is_err());
    change(c,json!({"op":"disable"})).await?;
    assert!(send("blocked").await.is_err());
    c.clone().handle("chat.approve",json!({"id":sid,"approval":approval,"decision":"deny"})).await?;
    wait_for(c,&sid,|s|ended(s,"new deny")).await?;
    change(c,json!({"op":"enable"})).await?;
    change(c,json!({"op":"rollback"})).await?;
    send("cancel").await?;
    wait_for(c,&sid,question).await?;
    c.clone().handle("chat.interrupt",json!({"id":sid})).await?;
    wait_for(c,&sid,|s|s["busy"]==false && s["approvals"]==json!([])).await?;
    send("malformed").await?;
    let rejected=wait_for(c,&sid,|s|s["busy"]==false && s["items"].as_array().unwrap().iter().any(|i|i["tone"]=="error")).await?;
    assert!(!rejected["items"].as_array().unwrap().iter().any(|i|i["text"]=="forged"));
    assert_eq!(rejected["items"].as_array().unwrap().iter().filter(|i|i["text"]=="malformed").count(),1);
    daemon.close().await;
    Ok(())
}

#[tokio::test]
async fn reserved_names_malformed_protocols_and_invalid_operations_fail_independently()->Result<()>{
    let f=Home::new()?;
    fs::write(f.paths.config.join("config.toml"),"[agents.'my.echo']\nrun='cat'\nchat='acp'\n")?;
    let daemon=start_daemon(f.paths.clone(),"127.0.0.1",0).await?;
    let c=&daemon.core;
    assert!(change(c,json!({"op":"install"})).await.unwrap_err().to_string().contains("reserved"));
    fs::write(f.paths.config.join("config.toml"),"")?;
    let manifest=f.package.join("plugin.toml");
    let original=fs::read_to_string(&manifest)?;
    for invalid in [original.replace("protocol = 1","protocol = 2"),
        original.replace("\"cat\"","\"./cat\""),
        original.replace("\"cat\"","\"cat\"\nenv = [\"SATURN_TOKEN\"]"),
        original.replace("[\"models\"]","[\"mcp\"]"),
        original.replace("[\"models\"]","[\"unregistered\"]"),
        original.replace("\"cat\"","\"nonexistent-3279-provider\"")] {
        fs::write(&manifest,invalid)?;
        assert!(change(c,json!({"op":"install"})).await.is_err());
    }
    fs::write(&manifest,original)?;
    let file=f.package.join("provider.rn");
    fs::write(file,r#"pub fn step(s,e) {if e.kind=="check"{return [s,[]];}; [s,[#{kind:"call",key:"x",method:"hello"}]]}"#)?;
    let err=c.clone().handle("packages.checkProvider",json!({"id":ID})).await.unwrap_err();
    assert!(format!("{err:#}").contains("Expected a JSON-RPC method"),"{err:#}");
    let err=change(c,json!({"op":"install"})).await.unwrap_err();
    assert!(format!("{err:#}").contains("invalid provider startup"),"{err:#}");
    assert!(!c.config().agents.iter().any(|a|a.name==ID));
    let checked=c.clone().handle("packages.checkProvider",json!({"id":"mistral-vibe"})).await?;
    assert_eq!(checked["launched"],false);
    assert_eq!(checked["source"],"bundled");
    assert!(c.config().agents.iter().any(|a|a.name=="vibe"));
    daemon.close().await;
    Ok(())
}

#[tokio::test]
async fn stale_preflight_cannot_release_another_prompt()->Result<()>{
    let f=Home::new()?;
    let manifest=f.package.join("plugin.toml");
    fs::write(&manifest,fs::read_to_string(&manifest)?.replace("[\"models\"]","[\"preflight\"]"))?;
    let file=f.package.join("provider.rn");
    fs::write(file,r#"
    pub fn step(s,e){
        let rows=[];
        match e.kind {
            "open" => rows.push(#{kind:"ready"}),
            "preflight" => {
                if provider::present(provider::get(e,"text",())) {
                    rows.push(#{kind:"error",message:"Preflight received private text"});
                } else {
                    rows.push(#{kind:"write",message:#{id:e.id}});
                }
            },
            "message" => {
                let previous=provider::get(s,"old",e.message.id);
                s.insert("old",e.message.id);
                rows.push(#{kind:"prepared",id:previous});
            },
            "send" => {
                rows.push(#{kind:"delta",id:"answer",text:e.text});
                rows.push(#{kind:"finish"});
            },
            _=>(),
        };
        [s,rows]
    }"#)?;
    let daemon=start_daemon(f.paths.clone(),"127.0.0.1",0).await?;
    let c=&daemon.core;
    change(c,json!({"op":"install"})).await?;
    let id=f.start(c,"first").await?;
    wait_for(c,&id,|v|ended(v,"first")).await?;
    c.clone().handle("chat.send",json!({"id":id,"text":"second"})).await?;
    let result=wait_for(c,&id,|v|v["busy"]==false && v.to_string().contains("Stale provider verification")).await?;
    assert!(!ended(&result,"second"));
    assert_eq!(result["items"].as_array().unwrap().iter().filter(|i|i["kind"]=="assistant").count(),1);
    daemon.close().await;
    Ok(())
}

#[tokio::test]
async fn fresh_chat_keeps_workspace_drops_history_and_checks_target_and_provider()->Result<()>{
    let f=Home::new()?;
    let daemon=start_daemon(f.paths.clone(),"127.0.0.1",0).await?;
    let c=&daemon.core;
    let hello=c.clone().handle("hello",json!({})).await?;
    assert_eq!(hello["capabilities"]["chat.fresh"],1);
    change(c,json!({"op":"install"})).await?;
    let sid=f.start(c,"first message").await?;
    let after_first=wait_for(c,&sid,|v|ended(v,"first message")).await?;
    c.clone().handle("chat.send",json!({"id":sid,"text":"second message"})).await?;
    let after_second=wait_for(c,&sid,|v|ended(v,"second message")).await?;
    let users:Vec<&str>=after_second["items"].as_array().unwrap().iter()
        .filter(|i|i["kind"]=="user").filter_map(|i|i["id"].as_str()).collect();
    assert_eq!(users.len(),2);
    let target=saturn_base::protocol::ChatTarget::from(&c.session(sid.as_str().unwrap())?);
    let mut stale=json!(target);
    stale["model"]=json!("other");
    assert!(c.clone().handle("chat.branch",json!({
        "id":sid,"message":users[0],"before":false,"fresh":{"expectedTarget":target,"title":"Fresh"}
    })).await.is_err());
    assert!(c.clone().handle("chat.branch",json!({
        "id":sid,"message":users[0],"before":true,"fresh":{"expectedTarget":stale,"title":"Fresh"}
    })).await.unwrap_err().to_string().contains("Chat settings changed"));
    assert!(c.clone().handle("chat.branch",json!({
        "id":sid,"message":users[0],"before":true,"fresh":{"expectedTarget":target,"title":"   "}
    })).await.is_err());
    assert!(c.clone().handle("chat.branch",json!({
        "id":sid,"message":users[1],"before":true,"fresh":{"expectedTarget":target,"title":"Fresh"}
    })).await.unwrap_err().to_string().contains("first message changed"));
    let created=c.clone().handle("chat.branch",json!({
        "id":sid,"message":users[0],"before":true,
        "fresh":{"expectedTarget":target,"title":"Fresh start\nsecond line"}
    })).await?;
    assert_ne!(created["id"],sid);
    assert_eq!(created["title"],"Fresh start");
    assert_eq!(created["cwd"],c.session(sid.as_str().unwrap())?.cwd);
    assert_eq!(created["model"],"echo");
    let empty=c.clone().handle("chat.get",json!({"id":created["id"]})).await?;
    assert_eq!(empty["items"],json!([]));
    c.clone().handle("chat.send",json!({"id":created["id"],"text":"fresh turn"})).await?;
    let fresh=wait_for(c,&created["id"],|v|ended(v,"fresh turn")).await?;
    assert_eq!(fresh["items"].as_array().unwrap().len(),2);
    assert_eq!(c.clone().handle("chat.get",json!({"id":sid})).await?["items"],after_second["items"]);
    assert_eq!(after_first["items"].as_array().unwrap().len(),2);
    change(c,json!({"op":"uninstall"})).await?;
    let count=c.clone().handle("sessions.list",json!({})).await?.as_array().unwrap().len();
    assert!(c.clone().handle("chat.branch",json!({
        "id":sid,"message":users[0],"before":true,"fresh":{"expectedTarget":target,"title":"Blocked"}
    })).await.is_err());
    assert_eq!(c.clone().handle("sessions.list",json!({})).await?.as_array().unwrap().len(),count);
    daemon.close().await;
    Ok(())
}
