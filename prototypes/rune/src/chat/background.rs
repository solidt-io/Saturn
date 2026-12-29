//! Unfocused chats keep receiving live events. Only the focused thread owns
//! the interactive composer, approval controls and attachment target.
use super::*;

pub(crate) fn observe(s:&mut State, ids:&[String]){
    let live=ids.iter().filter(|id| s.active.as_ref()!=Some(*id)).cloned()
        .chain(crate::inspector::tasks::watching(s)).collect::<HashSet<_>>();
    let next=live.difference(&s.chat.observed).cloned().collect::<Vec<_>>();
    s.chat.observed=live;
    for id in next{
        let machine=s.machine(&id).to_owned();
        let thread=s.chat.threads.entry(id.clone()).or_default();
        if thread.machine!=machine{
            *thread=Thread{machine:machine.clone(),..Thread::default()};
        }
        let epoch=thread.observation.wrapping_add(1);
        thread.observation=epoch;
        let host=machine.clone();
        s.request(&host,"chat.get",json!({"id":id}),move|s,result,_|{
            if !s.chat.observed.contains(&id) || s.active.as_ref()==Some(&id){return;}
            let Some(thread)=s.chat.threads.get_mut(&id).filter(|t|t.observation==epoch && t.machine==machine) else{return;};
            match decode(result,&id) {
                Ok(data)=>{thread.reset(data);thread.warning=None;},
                Err(e)=>thread.warning=Some(e),
            }
        });
    }
}

pub(crate) fn invalidate(s:&mut State,machine:&str){
    s.chat.limits.remove(machine);
    s.chat.observed.retain(|id|s.owners.get(id).map_or("",String::as_str)!=machine);
}

/// Use a bounded excerpt for an unfocused long conversation. Activating a
/// pane restores its complete virtualized timeline and local editor state.
pub(crate) fn background(s:&State,id:&str)->El{
    task_preview(s,id,id)
}
pub(crate) fn task_preview(s:&State,id:&str,slot:&str)->El{
    let t=&s.theme;
    let pane=surface(t).key(format!("conversation-{slot}")).w_full().h_full().min_w(0.).min_h(0.);
    let Some(thread)=s.chat.threads.get(id)else{return pane.child(label(&t.loading,t.chat_font,400.,t.muted).padding(20.))};
    let mut list=col().key(format!("chat-preview-{slot}")).role("log").w_full().min_h(0.).grow(1.)
        .px(20.).py(16.).gap(14.).scroll(ScrollSpec{stick_bottom:true});
    let count=thread.items.len();
    let start=count.saturating_sub(40);
    if start!=0{list=list.child(label(format!("{start} earlier messages · Focus to read all"),t.meta_font,450.,t.dim));}
    if thread.items.is_empty(){
        list=list.child(label(if thread.ready{&t.empty_chat}else{&t.loading},t.chat_font,400.,t.muted).wrap());
    }
    for (i,item) in thread.items.iter().enumerate().skip(start){
        let key=format!("background-{slot}-{i}");
        let limit=|text:&str|{
            if text.len()<=4096{text.to_string()}else{format!("{}…",&text[..text.floor_char_boundary(4096)])}
        };
        let row=match item{
            Item::User{text,images,..}=>{
                let text=visible_prompt(text);
                let text=if text.is_empty() && images.is_some(){String::from("Attachment")}else{limit(text)};
                row().w_full().child(spring()).child(label(text,t.chat_font,400.,t.text).wrap()
                    .padding(12.).radius(12.).fill(c(t.bubble)))
            },
            Item::Assistant{text,..}=>markdown(&limit(text),&key,s),
            Item::Tool{name,summary,..}=>row().center_y().gap(7.).child(icon("terminal",13.,t.dim))
                .child(label(format!("{name}  {}",limit(summary)),t.meta_font,450.,t.muted).truncate()),
            Item::Reasoning{..}=>label("Reasoning",t.meta_font,400.,t.dim),
            Item::Notice{text,..}=>label(limit(text),t.meta_font,400.,t.muted).wrap(),
        };
        list=list.child(row);
    }
    if let Some(message)=&thread.warning{list=list.child(label(message,t.meta_font,450.,t.error).wrap());}
    let pending=thread.approvals.len();
    let status=if pending>0{format!("{pending} pending · Review")}
        else if !thread.draft.text.is_empty(){"Resume draft".into()}
        else if thread.busy{"Working · Focus chat".into()}
        else{"Focus chat".into()};
    let focus=crate::style::button(format!("activate-chat-{slot}"),&status,format!("open:{id}"))
        .w_full().h(42.).px(17.).gap(8.).fill(c(t.panel))
        .child(icon("chat",14.,t.dim)).child(label(status,t.small_font,500.,if pending==0{t.muted}else{t.accent}));
    pane.child(list).child(focus)
}
