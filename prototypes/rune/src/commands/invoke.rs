use super::*;
use saturn_base::protocol::{CustomAction,SessionView};

fn config(s:&mut State,target:&str,tx:&mut Tx){
    match target{
        "reload"=>refresh(s,true),
        "check"=>{
            if !s.commands.enhanced {s.error=Some("This daemon does not support config checks.".into());return;}
            s.request("","rune.check",json!({}),|s,result,_|{
                let result=result.map(|v|format!("Valid configuration · {} commands · {} modules",
                    v["commands"].as_array().map_or(0,Vec::len),v["modules"].as_array().map_or(0,Vec::len)));
                s.commands.checking=Some(match result {Ok(text)=>{s.notice=Some(text.clone());text},Err(e)=>{s.error=Some(e.clone());e}});
            });
        }
        "edit"| "source" =>open_source(s,"init.rn",tx),
        name if name.starts_with("source:")=>open_source(s,&name[7..],tx),
        "inspect"=>settings::open(s,"keyboard",tx),
        "diagnostics"|"help"=>settings::open(s,"rune",tx),
        _=>s.error=Some(format!("Unknown configuration action {target}")),
    }
    tx.request_poll();
}

fn open_source(s:&mut State,target:&str, _tx:&mut Tx){
    if s.sample || !s.commands.trusted || !s.active().is_some_and(|a|s.machine(&a.id).is_empty()){
        s.error=Some("Open a local thread to launch your configured editor.".into());
        return;
    }
    let (path,line)=target.rsplit_once(':').and_then(|(file,line)|line.parse::<usize>().ok().map(|n|(file,n))).unwrap_or((target,1));
    let safe=matches!(path,"init.rn"|"keys.toml"|"ui.rn") ||
        path.starts_with("rune/") && path.ends_with(".rn") && path.split('/').all(saturn_rune::package::id);
    if !safe {s.error=Some("Invalid local source name".into());return;}
    let file=paths::paths().config.join(path);
    let params=json!({"sessionId":s.active,"file":file,"line":line});
    s.request("","editor.open",params,|s,reply,tx|s.open_reply("",reply,tx));
}

fn first(s:&mut State,tx:&mut Tx){
    if available(s) && s.commands.enhanced {run(s,"test.first",tx);return;}
    let Some(active)=s.active() else{s.error=Some("Open a thread to run a test.".into());return;};
    let params=json!({"projectId":active.project_id,"repo":active.repo,"branch":active.branch});
    let id=active.id.clone();
    let host=s.machine(&id).to_owned();
    s.request(&host.clone(),"config.repo",params,move|s,r,tx|{
        let config=match r{ Ok(v)=>v,Err(e)=>{s.error=Some(e);return;} };
        let Some(name)=config["tests"][0]["name"].as_str() else{s.notice=Some("No tests configured for this checkout".into());return;};
        let params=json!({"sessionId":id,"name":name});
        s.request(&host,"tests.run",params,move|s,r,tx|{
            match r{
                Ok(v)=>{
                    s.notice=Some(format!("Running {}",v["name"].as_str().unwrap_or("test")));
                    if s.active.as_ref()==Some(&id) && s.ui.inspector {inspector::open(s,tx);}
                }
                Err(e)=>s.error=Some(e),
            }
        });
        tx.request_poll();
    });
    tx.request_poll();
}

fn custom(s:&mut State,key:&str,tx:&mut Tx){
    let Some(b)=key.parse::<usize>().ok().and_then(|i|s.commands.config.as_ref()?.custom.get(i)).cloned() else{return;};
    if !s.commands.trusted || s.active().is_some_and(|x|!s.machine(&x.id).is_empty()){
        s.error=Some("Local shortcuts cannot launch commands on a remote checkout.".into());
        return;
    }
    match b.action {
        CustomAction::View=>{
            let view=match b.value.as_str(){
                "terminal"=>"chat","sessions"=>"threads","forge"=>"review","services"=>"services","board"=>"tasks",
                "usage"|"skills"|"wiki"|"settings"|"tasks"|"bots"=>&b.value,
                _=>{s.error=Some(format!("Unknown page {}",b.value));return;}
            };
            s.dispatch(view,tx);
        }
        CustomAction::Prompt=>view::seed(s,b.value,tx),
        CustomAction::Test|CustomAction::Command|CustomAction::Shell=>{
            let Some(active)=s.active()else{s.error=Some("Select a thread in the desired checkout first.".into());return;};
            if b.action==CustomAction::Shell {
                let params=json!({"projectId":active.project_id,"repo":active.repo,"branch":active.branch,
                    "kind":"command","command":b.value,"title":b.label});
                s.request("","sessions.create",params,|s,reply,tx|s.open_reply("",reply,tx));
            }else{
                s.dispatch("test.results",tx);
                inspector::run(s,if b.action==CustomAction::Test{"test"}else{"command"},&b.value,tx);
            }
            tx.request_poll();
        }
    }
}

pub fn dispatch(s:&mut State,action:&str,tx:&mut Tx)->bool{
    if let Some(key) = saturn_rune::commands::focus_key(action) {
        tx.focus_and_reveal(key, true);
        return true;
    }
    match action {
        name if name.starts_with("nav.") => navigation::run(s,name,tx),
        name if name.starts_with("doc.") => pages::doc_command(s,name,tx),
        name if name.starts_with("task.") => pages::task_command(s,name,tx),
        name if name.starts_with("find.") && !matches!(name, "find.file"|"find.grep") => view::find(s,name,tx),
        "thread.focus"|"thread.pin"|"thread.unpin"|"thread.read"|"thread.snooze"=>sidebar::keyboard::run(s,action,tx),
        "chat.messages"|"chat.quote"|"chat.approval" => chat::keyboard::run(s,action,tx),
        name if name.starts_with("design.") => crate::design::command(s,name,tx),
        "snapshots" | "dictation" | "recording.stop" | "recording.keep" | "recording.mark" | "recording.draw" => crate::media::dispatch(s, action, tx),
        "browser"=>browser::toggle(s,tx),
        "artifact"=>crate::design::toggle_panel(s,tx),
        "workers"=>inspector::workers::open(s,tx),
        "review.workspace"|"review.repositories"=>crate::pages::review_command(s,action,tx),
        name if name.starts_with("browser.")=>browser::action(s,name,tx),
        "test.first"=>first(s,tx),
        "services"|"test.results"=>{
            if s.active.is_none(){s.error=Some("Select a thread to inspect this checkout.".into());return true;}
            s.page.clear();
            s.ui.inspector=true;
            s.ui.last_device=false;
            inspector::show(s,action,tx);
        }
        "prefix"|"windows"|"windows.quick"|"leader"=>modes::start(s,action,tx),
        "session.view"=>s.dispatch(if s.active().is_some_and(|x|x.view==SessionView::Chat){"terminal_view"}else{"chat_view"},tx),
        "terminal.copy"|"terminal.paste"=>terminal::clipboard(s,action,tx),
        "terminal.external"=>terminal::open_external(s),
        "terminal.reload"=>{terminal::reconfigure(s);s.notice=Some("Reloaded terminal configuration.".into());}
        "find.file"=>editor::open_finder(s, false, tx),
        "find.grep"=>editor::open_finder(s, true, tx),
        "threads"=>sidebar::history::open(s,tx),
        name if name.starts_with("thread.jump.")=>sidebar::jump(s,&name[12..],tx),
        name if name.starts_with("config.")=>config(s,&name[7..],tx),
        name if name.starts_with("custom:")=>custom(s,&name[7..],tx),
        name if name.starts_with("user.")=>run(s,name,tx),
        _=>return false,
    }
    true
}
