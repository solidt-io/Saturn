//! A fast Enter after changing a model, effort or access mode is an intent
//! for that exact choice and draft. A transport error never replays it.
use super::*;
use saturn_base::protocol::Session;

pub(in crate::chat) struct Pending{
    ticket:u64,
    pub(in crate::chat) send:Option<prompt::Receipt>,
}

fn same(a:&Session,b:&Session)->bool{
    a.id==b.id && a.project_id==b.project_id && ChatTarget::from(a)==ChatTarget::from(b) &&
        a.view==b.view && a.archived==b.archived
}

fn confirmed(method:&str,params:&Value,old:&Session,row:&Session)->bool{
    if old.id!=row.id || old.cwd!=row.cwd || old.created_at!=row.created_at || old.project_id!=row.project_id ||
        row.archived || row.view!=SessionView::Chat{return false;}
    match method{
        "chat.switch"=>row.agent.as_deref()==params["agent"].as_str() &&
            row.model.as_deref().unwrap_or("")==params["model"].as_str().unwrap_or_default() &&
            row.access==old.access,
        "chat.access"=>row.agent==old.agent && row.model==old.model && row.effort==old.effort &&
            json!(row.access)==params["access"],
        "chat.effort"=>row.agent==old.agent && row.model==old.model && row.access==old.access &&
            row.effort.unwrap_or(Effort::Default).as_str()==params["effort"].as_str().unwrap_or_default(),
        _=>false,
    }
}

pub(in crate::chat) fn change(s:&mut State,method:&'static str,mut params:Value,tx:&mut Tx){
    let Some(row)=s.active().cloned()else{return;};
    let Some(thread)=current(s)else{return;};
    if thread.pending_choice.is_some() || thread.sending || thread.busy || !thread.queue.is_empty(){
        current_mut(s).warning=Some("Finish the current turn and its queue before changing chat settings.".into());
        return;
    }
    let generation=s.chat.generation;
    let host=s.machine(&row.id).to_owned();
    let ticket=s.sequence+1;
    s.chat.menu=None;
    let thread=current_mut(s);
    thread.pending_choice=Some(Pending{ticket,send:None});
    thread.warning=None;
    params["id"]=row.id.clone().into();
    s.request(&host.clone(),method,params.clone(),move|s,result,tx|{
        let Some(thread)=s.chat.threads.get_mut(&row.id)else{return;};
        if !thread.pending_choice.as_ref().is_some_and(|p|p.ticket==ticket){return;}
        let send=thread.pending_choice.take().unwrap().send;
        if s.machine(&row.id)!=host{return;}
        let Some(live)=s.sessions.iter().find(|r|r.id==row.id && r.created_at==row.created_at && !r.archived)else{return;};
        let active=s.active.as_ref()==Some(&row.id) && s.chat.generation==generation;
        let reply=result.and_then(|v|serde_json::from_value::<Session>(v).map_err(|e|e.to_string()));
        let updated=match reply{
            Ok(r) if confirmed(method,&params,&row,&r) && (same(live,&row) || same(live,&r))=>r,
            result=>{
                let why=result.err().unwrap_or_else(||"The selected settings changed before confirmation.".into());
                s.chat.threads.get_mut(&row.id).unwrap().warning=Some(format!("{why} Check the current model and access before sending."));
                return;
            }
        };
        if !same(live,&updated){s.put_session(&host,updated);}
        if !active{return;}
        let switched=method=="chat.switch";
        let unchanged=send.as_ref().is_some_and(|intent|intent.current(s));
        if switched{
            plan::set(current_mut(s),false);
            if s.active().is_some_and(|r|r.driver==Some(ChatDriver::Provider)){load(s,true,false);}
        }
        if let Some(intent)=send{
            if unchanged && (!switched || !intent.plan) && !crate::view::overlay_open(s){
                composer::submit(s,tx);
            }else{
                current_mut(s).warning=Some("Your draft or destination changed. Review it before sending.".into());
            }
        }
    });
    focus(tx);
    tx.request_poll();
}

pub(in crate::chat) fn hold(s:&mut State)->bool{
    if current(s).is_none_or(|t|t.pending_choice.is_none()){return false;}
    if let Some(intent)=prompt::Receipt::capture(s){
        current_mut(s).pending_choice.as_mut().unwrap().send=Some(intent);
    }
    true
}

pub(in crate::chat) fn status(thread:&Thread,t:&Appearance)->Option<El>{
    let pending=thread.pending_choice.as_ref()?;
    let held=pending.send.is_some();
    let text=if held{"Waiting for confirmation before sending…"}else{"Applying chat settings…"};
    let mut bar=row().key("chat-wait-choice").label(text).role("status").w_full().center_y().gap(8.)
        .child(label(text,12.,500.,t.muted).grow(1.).truncate());
    if held{
        bar=bar.child(button("cancel-held-send","Cancel send",t)
            .child(label("Cancel send",12.,550.,t.accent))
            .on_press(|s:&mut State|if let Some(p)=current_mut(s).pending_choice.as_mut(){p.send=None;}));
    }
    Some(bar)
}
