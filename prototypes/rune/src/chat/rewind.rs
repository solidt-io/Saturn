//! File writes require an explicit review tied to a session, message and
//! checkpoint. Combined rewinds run under the daemon's chat lifecycle lock.
use super::*;
use saturn_base::checkpoint;
use saturn_base::protocol::Session;

#[derive(Default)]
pub(super) struct Manager {
    combined:HashSet<String>,
    pending:HashSet<String>,
    review:Option<Review>,
}

impl Manager {
    pub(super) fn close(&mut self){self.review=None;}
}

pub(crate) fn capabilities(s:&mut State,machine:&str,hello:&Value){
    let capable=&mut s.chat.rewind.combined;
    if hello["capabilities"]["chat.rewindBranch"]==1 {capable.insert(machine.into());}
    else{capable.remove(machine);}
}

struct Review{
    session:String,
    machine:String,
    generation:u64,
    operation:Operation,
}

enum Operation {
    File{message:String,path:String,created:bool,redo:bool},
    Branch{message:String,draft:Option<String>,range:Option<checkpoint::Range>,files:bool},
}

fn eligible(s:&State,branch:bool)->bool{
    !s.sample && s.active().is_some_and(|row| !row.archived && row.view==SessionView::Chat
        && row.access!=Access::Readonly && (!branch || (row.driver.is_some() && row.parent_id.is_none() && handoff::main_chat(s).is_none()))
        && !s.chat.rewind.pending.contains(&row.id)
        && current(s).is_some_and(|t|t.ready && !t.busy && !t.sending && t.approvals.is_empty()
            && t.machine==s.machine(&row.id)))
}

fn open(s:&mut State,operation:Operation,tx:&mut Tx){
    let Some(id)=s.active.clone() else{return};
    if !eligible(s,matches!(operation,Operation::Branch{..})){
        s.error=Some("Choose an idle, writable conversation first.".into());return;
    }
    s.chat.rewind.review=Some(Review{machine:s.machine(&id).to_owned(),session:id,generation:s.chat.generation,operation});
    tx.focus_when_shown("checkpoint-cancel",false);
}

fn range(thread:&Thread,message:&str)->Option<checkpoint::Range>{
    checkpoint::before(&thread.items,thread.turn_order.iter().filter_map(|id|thread.turns.get(id)),message)
}

pub(super) fn branch(s:&mut State,message:&str,before:bool,tx:&mut Tx){
    let Some(thread)=current(s) else{return};
    let draft=match thread.items.iter().find(|it|it.id()==message){
        Some(Item::User{text,..}) if before=>Some(visible_prompt(text).to_owned()),
        Some(Item::Assistant{..}) if !before=>None,
        _=>return,
    };
    let files=if before && s.chat.rewind.combined.contains(&thread.machine){range(thread,message)}else{None};
    open(s,Operation::Branch{message:message.into(),draft,range:files,files:false},tx);
}

pub(super) fn file(s:&State,thread:&Thread,id:&str,record:&Value)->Option<El>{
    if !checkpoint::restorable(record)||!eligible(s,false){return None;}
    let t=&s.theme;
    let message=id.to_owned();
    let path=record["path"].as_str()?.to_owned();
    let redo=thread.undone.contains(&(message.clone(),path.clone()));
    let title=if redo{"Redo change"}else{"Undo change"};
    let created=record["created"]==true;
    Some(row().w_full().px(10.).py(7.).center_y().gap(10.)
        .child(label("Includes other edits during this turn.",12.,430.,t.muted).grow(1.).truncate())
        .child(button(format!("restore-{id}-{path}"),title,t).fill(c(t.button)).gap(5.)
            .child(icon("undo",13.,t.text)).child(label(title,12.,550.,t.text))
            .on_press(move|s:&mut State,tx:&mut Tx|open(s,Operation::File{
                message:message.clone(),path:path.clone(),created,redo},tx))))
}

pub(crate) fn visible(s:&State)->bool{s.chat.rewind.review.is_some()}
fn cancel(s:&mut State,_:&mut Tx){s.chat.rewind.close();}

fn submit(s:&mut State,tx:&mut Tx){
    let Some(review)=s.chat.rewind.review.take() else{return};
    let Review{session,machine,generation,operation}=review;
    let branch=matches!(operation,Operation::Branch{..});
    if s.active.as_ref()!=Some(&session)||generation!=s.chat.generation
        ||machine!=s.machine(&session)||!eligible(s,branch){
        s.error=Some("This session changed. Review the current conversation again.".into());return;
    }
    let mut paths=Vec::new();
    let (method,params)=match &operation{
        Operation::File{message,path,redo,..}=>{
            paths.push(path.clone());
            ("chat.restoreFile",json!({"id":session,"message":message,"path":path,"redo":redo}))
        }
        Operation::Branch{message,range:Some(saved),files:true,..}=>{
            if !s.chat.rewind.combined.contains(&machine) || current(s).and_then(|t|range(t,message)).as_ref()!=Some(saved){
                s.error=Some("This checkpoint changed. Review the latest files first.".into());return;
            }
            paths=saved.paths.clone();
            ("chat.rewindFiles",json!({"id":session,"messages":saved.messages,"branchBefore":message}))
        }
        Operation::Branch{message,draft,files:false,..}=>
            ("chat.branch",json!({"id":session,"message":message,"before":draft.is_some()})),
        _=>return,
    };
    if !s.chat.rewind.pending.insert(session.clone()){return;}
    s.request(&machine.clone(),method,params,move|s,result,tx|{
        s.chat.rewind.pending.remove(&session);
        if s.machine(&session)!=machine||!s.sessions.iter().any(|row|row.id==session){return;}
        let active=s.active.as_ref()==Some(&session)&&generation==s.chat.generation;
        if !paths.is_empty(){
            workspace::refresh(s,&session);
            crate::editor::refresh(s,&machine,&session,&paths,tx);
        }
        let value=match result{
            Ok(data)=>data,
            Err(error)=>{s.error=Some(format!("Check the conversation and workspace before retrying. {error}"));return;}
        };
        match operation{
            Operation::File{message,path,redo,..}=>{
                if value!=true{s.error=Some("Could not verify the file change. Check the workspace.".into());return;}
                if let Some(thread)=s.chat.threads.get_mut(&session){
                    if redo{thread.undone.remove(&(message,path.clone()));}
                    else{thread.undone.insert((message,path.clone()));}
                }
                s.notice=Some(format!("{} · {path}", if redo{"Change reapplied"}else{"Change undone"}));
            }
            Operation::Branch{draft,files,..}=>{
                let row=if files{value["session"].clone()}else{value};
                let Ok(created)=serde_json::from_value::<Session>(row) else {
                    s.error=Some("Could not verify the new conversation. Check the sidebar and workspace.".into());return;
                };
                if created.id==session||!s.sessions.iter().any(|row|row.id==session&&row.project_id==created.project_id&&row.cwd==created.cwd){
                    s.error=Some("The daemon returned an unexpected conversation.".into());return;
                }
                let id=created.id.clone();
                s.put_session(&machine,created);
                if active{s.open(&id,tx);}
                if let Some(text)=draft{
                    let thread=s.chat.threads.entry(id.clone()).or_insert_with(||Thread{machine:machine.clone(),..Thread::default()});
                    if thread.machine==machine && thread.draft.text.is_empty(){
                        thread.draft.replace_text_recorded(text);
                        if active{tx.focus_when_shown(INPUT,false);}
                    }
                }
                if !active{s.notice=Some("Created a conversation in the sidebar.".into());}
            }
        }
    });
    tx.request_poll();
}

pub(crate) fn modal(s:&State,cx:&Cx<State>)->Option<El>{
    let review=s.chat.rewind.review.as_ref()?;
    let t=&s.theme;
    let mut option=None;
    let mut paths:&[String]=&[];
    let (title,action,detail,danger)=match &review.operation{
        Operation::File{path,redo,created,..}=>{
            paths=std::slice::from_ref(path);
            let detail=match (created,redo){
                (true,false)=>"Remove the new file created during this turn?",
                (_,true)=>"Restore this file to its state at the end of the turn?",
                _=>"Restore this file to its state before the turn?",
            };
            (if *redo{"Redo change?"}else{"Undo change?"},if *redo{"Redo change"}else{"Undo change"},detail.into(),true)
        }
        Operation::Branch{range:Some(r),files:true,..}=>{
            paths=&r.paths;
            ("Rewind conversation and files?","Rewind files",
            format!("Restore {} {} from before {} {} and open the prompt in a new conversation. Newly created files may be removed. The original conversation stays available.",paths.len(),if paths.len()==1{"file"}else{"files"},r.messages.len(),if r.messages.len()==1{"turn"}else{"turns"}),true)
        }
        Operation::Branch{draft:Some(_),range,..}=>{
            option=range.as_ref().map(|_|button("checkpoint-files","Review files",t).child(label("Review files",13.,530.,t.waiting))
                .on_press(|s:&mut State,tx:&mut Tx|{
                    if let Some(Review{operation:Operation::Branch{files,..},..})=&mut s.chat.rewind.review{*files=true;}
                    tx.focus_when_shown("checkpoint-cancel",false);
                }));
            ("Rewind to this prompt?","Rewind chat","Open an editable draft in a separate chat. Reattach any files or images. The original thread and workspace stay as they are.".into(),false)
        }
        Operation::Branch{..}=>("Fork from this reply?","Fork chat","Start a separate chat with the text history through this reply. Both conversations share the same workspace.".into(),false),
    };
    let mut body=col().key("checkpoint-review").role("dialog").label(title).modal_tx(true,cancel)
        .w(490.).max_w_frac(0.94).max_h((cx.window_height()-36.).max(200.)).scroll(ScrollSpec::default())
        .padding(18.).gap(12.).radius(12.).fill(c(t.elevated)).border(1.,c(t.border))
        .child(label(title,17.,600.,t.text)).child(label(detail,13.,430.,t.muted).wrap());
    if !paths.is_empty(){
        let mut files=col().w_full().gap(5.).max_h(180.).scroll(ScrollSpec::default()).padding(10.).fill(c(t.code)).radius(9.);
        for path in paths{files=files.child(mono(path,12.,t.text).wrap_anywhere());}
        body=body.child(files).child(label("This includes edits made concurrently during the selected turns. Later file edits prevent a restore.",13.,450.,t.waiting).wrap());
    }
    let mut line=row().w_full().center_y().gap(9.)
        .child(button("checkpoint-cancel","Cancel",t).child(label("Cancel",13.,500.,t.text)).on_press(cancel)).child(spring());
    if let Some(extra)=option{line=line.child(extra);}
    line=line.child(button("checkpoint-confirm",action,t).fill(c(if danger{t.error_panel}else{t.selected}))
        .child(label(action,13.,560.,if danger{t.error}else{t.text})).on_press(submit));
    Some(col().pin(Some(0.),Some(0.),Some(0.),Some(0.)).center().fill(c(0x000000).alpha(0.54)).child(body.child(line)))
}
