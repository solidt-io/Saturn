//! PTYs are owned by the daemon. A grid captures a local attachment token.
//! Reordering a split, changing focus or reusing a session ID never retargets
//! the callback that a previous frame or request installed.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT:AtomicU64=AtomicU64::new(1);

pub(super) fn token()->u64{ NEXT.fetch_add(1,Ordering::Relaxed) }

pub(super) fn all(s:&State)->impl Iterator<Item=&Terminal>{
    std::iter::once(&s.terminal).chain(&s.other_terminals)
}

pub(super) fn keyed<'a>(s:&'a State,key:&str)->Option<&'a Terminal>{
    all(s).find(|term|term.key==key && !matches!(term.phase,Phase::Closed))
}

pub(super) fn route(s:&State,machine:&str,name:&str,data:&Value)->Option<u64>{
    all(s).find(|term|{
        term.machine==machine && data["id"]==term.id && match &term.via {
            Some(via)=>name=="hub.pty.data" && data["name"]==via.name,
            None=>matches!(name,"pty.data"|"pty.exit"),
        }
    }).map(|term|term.token)
}

/// The parser, input handlers and transport share the same state transitions
/// for every grid. Only synchronous callbacks run here. Asynchronous replies
/// carry their own token and must select the same attachment again.
pub(super) fn with<R:Default>(s:&mut State,id:u64,job:impl FnOnce(&mut State)->R)->R{
    if s.terminal.token==id{return job(s);}
    let Some(i)=s.other_terminals.iter().position(|t|t.token==id) else{return R::default();};
    std::mem::swap(&mut s.terminal,&mut s.other_terminals[i]);
    let result=job(s);
    std::mem::swap(&mut s.terminal,&mut s.other_terminals[i]);
    result
}

pub(super) fn link(s:&mut State,machine:&str,online:bool){
    let ids=all(s).filter(|term|term.machine==machine).map(|t|t.token).collect::<Vec<_>>();
    for id in ids {with(s,id,|s|super::connect(s,machine,online));}
}

fn release(s:&mut State,old:Terminal) {
    if !s.sample && matches!(old.phase,Phase::Attaching{..}|Phase::Ready|Phase::Exited|Phase::Failed(_)) {
        let (method,params)=old.route("pty.detach",json!({}));
        s.request(&old.machine,method,params,|_,_,_|{});
    }
}

pub(super) fn clear(s:&mut State){
    let other=std::mem::take(&mut s.other_terminals);
    for term in other{release(s,term);}
}

pub(crate) fn sync(s:&mut State,targets:&[String],selected:Option<&str>,tx:&mut Tx){
    if s.terminal.via.is_some(){close_via(s,tx);}
    if targets.is_empty(){
        clear(s);
        close(s,tx);
        return;
    }
    let mut old=std::mem::take(&mut s.other_terminals);
    old.insert(0,std::mem::take(&mut s.terminal));
    for (i,id) in targets.iter().enumerate(){
        let machine=s.machine(id);
        let mut term=if let Some(index)=old.iter().position(|t|t.id==*id && t.machine==machine && t.via.is_none()){
            old.remove(index)
        }else{
            Terminal{id:id.clone(), machine:machine.to_owned(),phase:Phase::Sizing,..Default::default()}
        };
        // Keep a grid's key stable after reordering. The first terminal still
        // has the existing single-terminal accessible name.
        if term.key==GRID && i!=0 && (s.terminal.key==GRID || s.other_terminals.iter().any(|t|t.key==GRID)){
            term.key=format!("{GRID}:{}",term.token);
        }
        if selected==Some(id){
            tx.focus_when_shown(&term.key,false);
        }
        if i==0{s.terminal=term;}else{s.other_terminals.push(term);}
    }
    for t in old{release(s,t);}
}

pub(crate) fn focus_id(s:&State,id:&str,tx:&mut Tx) {
    if let Some(t)=all(s).find(|t|t.id==id && t.via.is_none()){
        tx.focus_when_shown(&t.key,false);
    }
}

pub(crate) fn render_id(s:&State,id:&str)->El{
    match all(s).find(|t|t.id==id && t.via.is_none()){
        Some(t)=>pane(s,t),
        None=>col().child(label("Terminal unavailable",13.,450.,s.theme.dim)),
    }
}
