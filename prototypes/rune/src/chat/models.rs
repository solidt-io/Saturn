//! Live agents from the session's owning machine. Opening a conversation fetches
//! capability metadata only. Opening the picker can discover the actual models.
use super::*;
mod change;
pub(super) use change::{Pending,hold,change,status};
use saturn_base::protocol::{AgentDef,Effort};

#[derive(Default)]
pub(super) struct Picker {
    agents:Vec<AgentDef>,
    query:TextEdit,
    selected:String,
    list:bool,
    pending:bool,
    error:Option<String>,
    request:u64,
}

fn agent<'a>(s:&'a State,name:&str)->Option<&'a AgentDef>{
    s.chat.models.agents.iter().find(|a|a.name==name)
}

pub(super) fn available(s:&State,cap:&str)->bool {
    s.active().is_some_and(|session|{
        session.driver!=Some(ChatDriver::Provider) ||
        session.agent.as_deref().and_then(|id|agent(s,id)).and_then(|a|a.provider.as_ref()).is_some_and(|p|p.has(cap))
    })
}
pub(super) fn supports_images(s:&State)->bool{
    let Some(session)=s.active().filter(|row|row.driver==Some(ChatDriver::Provider)) else{return true;};
    let Some(info)=session.agent.as_deref().and_then(|id|agent(s,id)).and_then(|a|a.provider.as_ref()) else{return true;};
    info.has("images") && session.model.as_ref().and_then(|m|info.images.get(m)).copied().unwrap_or(true)
}
pub(super) fn can_steer(s:&State)->bool{
    match s.active().and_then(|row|row.driver){
        Some(ChatDriver::Pi)=>true,
        Some(ChatDriver::Provider)=>available(s,"steer"),
        _=>false,
    }
}
pub(super) fn can_access(s:&State,value:&str)->bool{
    if value=="ask"{return true;}
    if value=="auto" && s.active().is_some_and(|r|r.driver==Some(ChatDriver::Acp)){return false;}
    available(s,value)
}

pub(super) fn load(s:&mut State,metadata:bool,refresh:bool){
    let Some(id)=s.active.clone() else{return};
    let machine=s.machine(&id).to_owned();
    let generation=s.chat.generation;
    let ui=&mut s.chat.models;
    ui.request=ui.request.wrapping_add(1);
    let request=ui.request;
    ui.pending = !metadata;
    ui.error=None;
    let params=if metadata{json!({"metadataOnly":true})}else if refresh{json!({"refresh":true})}else{json!({})};
    s.request(&machine,"agents.list",params,move|s,result,_|{
        if generation!=s.chat.generation||s.active.as_ref()!=Some(&id)||s.chat.models.request!=request{return;}
        let ui=&mut s.chat.models;
        ui.pending=false;
        match result.and_then(|v|serde_json::from_value::<Vec<AgentDef>>(v).map_err(|e|e.to_string())){
            Ok(rows)=>ui.agents=rows.into_iter().filter(|a|a.chat.is_some() && a.installed!=Some(false)).collect(),
            Err(e)=>if !metadata{ui.error=Some(e);},
        }
    });
}

pub(super) fn open(s:&mut State,tx:&mut Tx){
    let Some(session)=s.active() else{return};
    let model=session.model.clone().unwrap_or_default();
    let name=session.agent.clone().unwrap_or_default();
    s.chat.model=TextEdit::new(model);
    s.chat.models.selected=name;
    s.chat.models.query.clear();
    s.chat.models.list=false;
    load(s,false,false);
    tx.focus("chat-model-id",false);
    tx.request_poll();
}

fn apply(s:&mut State,tx:&mut Tx){
    let id=s.chat.models.selected.clone();
    if id.is_empty(){return;}
    s.chat.menu=None;
    let params=json!({"agent":id,"model":s.chat.model.text.trim()});
    change(s,"chat.switch",params,tx);
}

pub(super) fn render(s:&State,mut menu:El)->El{
    let Some(session)=s.active() else{return menu;};
    let t=&s.theme;
    let ui=&s.chat.models;
    let chosen=agent(s,&ui.selected);
    let active=session.agent.as_deref()==Some(ui.selected.as_str());
    let name=chosen.and_then(|a|a.provider.as_ref()).map_or(ui.selected.as_str(),|p|p.label.as_str());
    let header=button("chat-agents","Switch agent",t).min_w(0.).grow(1.).justify_start().gap(7.)
        .child(icon("sparkle",15.,t.accent))
        .child(label(name,13.,600.,t.text).grow(1.).truncate()).child(icon("chev-d",11.,t.muted))
        .on_press(|s:&mut State|{let p=&mut s.chat.models;p.list = !p.list;p.query.clear();});
    menu=menu.w(326.).gap(5.).child(row().w_full().gap(4.).center_y().child(header)
        .child(button("chat-model-refresh","Refresh models",t).child(icon("refresh",14.,t.muted))
            .on_press(|s:&mut State,tx:&mut Tx|{if !s.chat.models.pending{load(s,false,true);tx.request_poll();}})));
    if ui.pending{menu=menu.child(label("Loading models…",12.,400.,t.muted).px(6.));}
    if let Some(e)=&ui.error{menu=menu.child(label(e,12.,450.,t.waiting).wrap_anywhere());}
    if ui.list{
        let mut list=col().w_full().gap(2.);
        for a in &ui.agents{
            if session.access==Access::Readonly && !matches!(a.chat,Some(ChatDriver::Codex|ChatDriver::Claude|ChatDriver::Pi)){continue;}
            let key=a.name.clone();
            let title=a.provider.as_ref().map_or_else(||key.clone(),|p|p.label.clone());
            let default=a.models.first().cloned().unwrap_or_default();
            list=list.child(button(format!("chat-agent-{key}"),title.clone(),t)
                .w_full().justify_start().gap(8.).child(icon(if key==ui.selected{"check"}else{"terminal"},13.,t.accent))
                .child(label(title,13.,500.,t.text).grow(1.).truncate()).on_press(move|s:&mut State|{
                    s.chat.model=TextEdit::new(s.active().filter(|x|x.agent.as_ref()==Some(&key)).and_then(|x|x.model.clone()).unwrap_or_else(||default.clone()));
                    s.chat.models.selected=key.clone();
                    s.chat.models.list=false;
                    s.chat.models.query.clear();
                }));
        }
        return menu.child(col().w_full().max_h(250.).scroll(Default::default()).child(list));
    }
    let package=chosen.and_then(|a|a.provider.as_ref());
    if let Some(info)=package && let Some(message)=&info.message{
        menu=menu.child(label(message,12.,450.,t.waiting).wrap_anywhere().px(5.));
    }
    if let Some(def)=chosen.filter(|a|!a.models.is_empty()){
        let mut rows=col().w_full().gap(2.);
        let q=ui.query.text.trim().to_lowercase();
        if def.models.len()>4 {
            menu=menu.child(text_input(&ui.query,TextStyle::new(13.,400.)).key("chat-model-filter")
                .label("Filter models").single_line().h(31.).px(8.).radius(6.).fill(c(t.code))
                .placeholder("Filter models",c(t.dim)).color(c(t.text)).on_edit(|s:&mut State|&mut s.chat.models.query));
        }
        for (i,id) in def.models.iter().enumerate(){
            let title=package.and_then(|p|p.labels.get(id)).unwrap_or(id);
            if !format!("{title} {id}").to_lowercase().contains(&q){continue;}
            let selected=id==&s.chat.model.text;
            let value=id.clone();
            let mut item=button(format!("chat-model-choice-{i}"),format!("Use {title}"),t)
                .w_full().h(29.).justify_start().gap(8.)
                .child(label(title,13.,if selected{600.}else{400.},if selected{t.accent}else{t.text}).grow(1.).truncate());
            if package.is_some_and(|p|p.images.get(id)==Some(&true)) {
                item=item.child(icon("image",14.,t.muted).label("Supports images"));
            }
            if selected{item=item.child(icon("check",13.,t.accent));}
            rows=rows.child(item.on_press(move|s:&mut State,tx:&mut Tx|{
                s.chat.model=TextEdit::new(value.clone());
                apply(s,tx);
            }));
        }
        menu=menu.child(col().w_full().max_h(124.).scroll(Default::default()).child(rows));
    }
    menu=menu.child(row().w_full().center_y().gap(5.)
        .child(text_input(&s.chat.model,TextStyle::new(t.chat_font,400.))
            .key("chat-model-id").label("Model ID").single_line().placeholder("Model ID",c(t.dim))
            .w(0.).grow(1.).h(34.).px(8.).radius(6.).color(c(t.text)).fill(c(t.code))
            .on_edit(|s:&mut State|&mut s.chat.model).on_submit(apply))
        .child(button("chat-menu-model","Switch model",t).child(label("Apply",13.,550.,t.accent)).on_press(apply)));
    if !active{return menu;}
    let current_id=session.model.as_deref().unwrap_or_default();
    let levels=chosen.map_or_else(||Effort::fallback(session.driver,current_id),|a|a.effort_options(current_id));
    if levels.is_empty(){return menu;}
    let mut group=row().w_full().gap(4.);
    let mut count=0;
    for (name,title) in [("default","Default"),("low","Low"),("medium","Medium"),("high","High"),("xhigh","Extra high"),("max","Max"),("ultra","Ultra"),("persistent","Persistent")]{
        let Some(effort)=Effort::parse(name) else{continue};
        if effort.validate(session.driver).is_err() || effort!=Effort::Default && !levels.contains(&effort){continue;}
        if count==0{menu=menu.child(label("Reasoning",12.,500.,t.muted).px(6.).pt(4.));}
        let on=effort==session.effort.unwrap_or(Effort::Default);
        group=group.child(button(format!("chat-menu-{name}"),title,t)
            .fill(c(if on{t.selected}else{t.button})).radius(6.).grow(1.)
            .child(label(title,12.,500.,if on{t.text}else{t.muted}))
            .on_press(move|s:&mut State,tx:&mut Tx|change(s,"chat.effort",json!({"effort":name}),tx)));
        count+=1;
        if count%4==0{menu=menu.child(group);group=row().w_full().gap(4.);}
    }
    if count%4!=0 {menu=menu.child(group);}
    menu
}
