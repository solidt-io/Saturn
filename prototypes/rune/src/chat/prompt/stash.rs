//! Only an explicit action can take local text and files from one composer
//! to another. The active machine is never contacted by this sheet.
use super::*;
use pictures::Job;
use std::sync::Arc;
use vault::{Prepared,Prompt,Snapshot,Vault};

mod vault;

enum ResultPage {
    Loaded(Snapshot),
    Changed(Prepared,Option<Prompt>),
}

pub(super) struct Sheet {
    destination:Destination,
    vault:Vault,
    page:Option<Snapshot>,
    task:Option<Job<ResultPage>>,
    error:Option<String>,
    search:TextEdit,
    remove:Option<String>,
}

impl Prompt {
    fn capture(s:&State,draft:Draft)->Option<Self>{
        let edit=draft.body(s)?;
        if edit.is_composing(){return None;}
        let text=match draft {
            Draft::Chat(_) if !current(s)?.citations.is_empty()=>conversation::compose(current(s)?),
            _=>edit.text.clone(),
        };
        Some(Self{text,items:draft.items(s)?.to_vec()})
    }

    fn install(self,s:&mut State,draft:Draft,tx:&mut Tx){
        // No callback can run between the destination check and this edit.
        *draft.edit(s).expect("current stash destination")=self.items;
        let edit=draft.body_mut(s).expect("current stash composer");
        edit.replace_text(&self.text);
        edit.set_selection(self.text.len(),self.text.len());
        match draft {
            Draft::Chat(_)=>{
                let thread=current_mut(s);
                thread.preview=false;
                thread.reattach=false;
                thread.recalled=None;
                thread.citations.clear();
                thread.warning=None;
                conversation::reset(s);
            }
            Draft::Compose(_)=>files::attached(s),
        }
        tx.focus_when_shown(draft.input(),false);
    }
}

pub(super) fn open(s:&mut State,draft:Draft,tx:&mut Tx){
    let Some(destination)=draft.destination(s) else {
        draft.error(s,"Wait for the current upload or choose an available composer.".into());
        return;
    };
    if s.sample && s.chat.prompt.sample.is_none(){
        match tempfile::tempdir(){
            Ok(dir)=>s.chat.prompt.sample=Some(Arc::new(dir)),
            Err(e)=>return draft.error(s,e.to_string()),
        }
    }
    let vault=Vault::new(&crate::paths::paths().state,destination.profile.as_deref(),s.chat.prompt.sample.clone());
    s.chat.menu=None;
    s.chat.prompt.stash=Some(Sheet{destination,vault,page:None,task:None,error:None,search:TextEdit::default(),remove:None});
    reload(s,tx);
}

fn reload(s:&mut State,tx:&mut Tx){
    let Some(sheet)=s.chat.prompt.stash.as_mut().filter(|x|x.task.is_none())else{return;};
    let vault=sheet.vault.clone();
    sheet.remove=None;
    sheet.error=None;
    sheet.page=None;
    match Job::spawn(s.chat.pictures.wake.clone(),move||vault.load().map(ResultPage::Loaded).map_err(|e|format!("{e:#}"))){
        Ok(task)=>sheet.task=Some(task),
        Err(e)=>sheet.error=Some(e),
    }
    tx.focus_when_shown("stash-search",false);
    tx.request_poll();
}

pub(crate) fn visible(s:&State)->bool{s.chat.prompt.stash.is_some()}

fn cancel(s:&mut State,tx:&mut Tx){
    if let Some(sheet)=s.chat.prompt.stash.take() && sheet.current(s){
        tx.focus_when_shown(sheet.destination.draft.input(),false);
    }
}

impl Sheet{
    fn current(&self,s:&State)->bool{
        self.destination.draft.destination(s).as_ref()==Some(&self.destination)
    }

    fn swap(&mut self,s:&State,id:Option<String>,remove:bool)->Result<(),String>{
        if self.task.is_some() || !self.current(s){return Ok(());}
        let Some(snapshot)=self.page.clone() else{return Ok(());};
        let draft=if remove{
            if id.is_none() || self.remove!=id {return Err("Select the saved prompt to delete again.".into());}
            None
        }else{
            Some(Prompt::capture(s,self.destination.draft).ok_or("Finish entering text before saving this prompt.")?)
        };
        self.error=None;
        self.remove=None;
        self.task=Some(Job::spawn(s.chat.pictures.wake.clone(),move||{
            let change=snapshot.prepare(id.as_deref(),draft.clone()).map_err(|e|format!("{e:#}"))?;
            Ok(ResultPage::Changed(change,draft))
        })?);
        Ok(())
    }

    fn receive(&mut self,s:&mut State,tx:&mut Tx,result:Result<ResultPage,String>)->Result<bool,String>{
        self.task=None;
        match result?{
            ResultPage::Loaded(page)=>self.page=Some(page),
            ResultPage::Changed(action,before)=>{
                let draft=self.destination.draft;
                if let Some(before)=&before{
                    if !Prompt::capture(s,draft).is_some_and(|now|now.same(before)) {
                        return Err("Your draft changed. Nothing was replaced. Review it and try again.".into());
                    }
                    if action.restored.as_ref().is_some_and(|p|p.items.iter().any(Attachment::is_image))
                        && !draft.accepts_images(s) {
                        return Err("Choose a model with image support before restoring this prompt.".into());
                    }
                    if draft.edit(s).is_none() || draft.body_mut(s).is_none(){
                        return Err("The composer is unavailable. The saved prompt is unchanged.".into());
                    }
                }
                let (next,restored)=action.commit().map_err(|e|format!("{e:#}"))?;
                if before.is_some(){
                    restored.unwrap_or_default().install(s,draft,tx);
                    return Ok(true);
                }
                self.page=Some(next);
                tx.focus_when_shown("stash-search",false);
            }
        }
        Ok(false)
    }
}

pub(super) fn tick(s:&mut State,tx:&mut Tx)->bool{
    let Some(mut sheet)=s.chat.prompt.stash.take() else{return false;};
    if !sheet.current(s){return true;}
    let result=sheet.task.as_ref().and_then(Job::take);
    let changed=result.is_some();
    if let Some(result)=result{
        match sheet.receive(s,tx,result){
            Ok(true)=>return true,
            Ok(false)=>(),
            Err(e)=>sheet.error=Some(e),
        }
    }
    s.chat.prompt.stash=Some(sheet);
    changed
}

fn start(s:&mut State,id:Option<String>,remove:bool,tx:&mut Tx){
    let Some(mut sheet)=s.chat.prompt.stash.take()else{return;};
    if let Err(e)=sheet.swap(s,id,remove){sheet.error=Some(e);}
    s.chat.prompt.stash=Some(sheet);
    tx.request_poll();
}

pub(crate) fn compose_button(s:&State)->El{
    tool("dialog-stash","archive","Prompt stash",16.,&s.theme)
        .on_press(|s:&mut State,tx:&mut Tx|if let Some(g)=files::generation(s){open(s,Draft::Compose(g),tx)})
}

fn rows(sheet:&Sheet,page:&Snapshot,t:&Appearance)->El{
    let q=sheet.search.text.trim().to_lowercase();
    let mut list=col().w_full().gap(4.);
    let mut matched=0;
    for (i,entry) in page.entries.iter().enumerate(){
        let filenames=entry.names().collect::<Vec<_>>().join(", ");
        if !q.is_empty() && !entry.title.to_lowercase().contains(&q) && !filenames.to_lowercase().contains(&q){continue;}
        matched+=1;
        let title=if entry.title.is_empty(){"Attachments only"}else{entry.title.as_str()};
        let id=entry.id.clone();
        let mut detail=col().min_w(0.).grow(1.).gap(3.)
            .child(label(title,13.,510.,t.text).w_full().truncate());
        if !filenames.is_empty(){
            detail=detail.child(label(&filenames,12.,430.,t.muted).w_full().truncate());
        }
        let mut line=row().w_full().center_y().gap(6.)
            .child(row().key(format!("stash-open-{i}")).role("button").label(format!("Restore {title} {filenames}"))
                .focusable(true).center_y().min_w(0.).grow(1.).gap(9.).px(10.).py(10.)
                .hover(c(t.hover)).radius(8.)
                .child(icon(if filenames.is_empty(){"chat"}else{"doc"},15.,t.muted))
                .child(detail)
                .on_press(move|s:&mut State,tx:&mut Tx|start(s,Some(id.clone()),false,tx)));
        let id=entry.id.clone();
        if sheet.remove.as_ref()==Some(&id){
            line=line
                .child(button("stash-keep","Keep prompt",t).child(label("Keep",12.,500.,t.muted))
                    .on_press(|s:&mut State|if let Some(sheet)=&mut s.chat.prompt.stash{sheet.remove=None;}))
                .child(button("stash-confirm","Delete saved prompt and attachments",t)
                    .fill(c(t.error_panel)).child(label("Delete",12.,550.,t.error))
                    .on_press(move|s:&mut State,tx:&mut Tx|start(s,Some(id.clone()),true,tx)));
        }else{
            line=line.child(tool(format!("stash-delete-{i}"),"x","Delete saved prompt",14.,t)
                .on_press(move|s:&mut State|if let Some(sheet)=&mut s.chat.prompt.stash{sheet.remove=Some(id.clone());}));
        }
        list=list.child(line);
    }
    if matched==0{
        let text=if page.entries.is_empty(){"No saved prompts on this profile yet."}else{"No saved prompts match the search."};
        list=list.child(label(text,13.,420.,t.muted).px(8.).py(12.));
    }
    list
}

pub(crate) fn modal(s:&State,cx:&Cx<State>)->Option<El>{
    let sheet=s.chat.prompt.stash.as_ref()?;
    let t=&s.theme;
    let draft=sheet.destination.draft;
    let has_files=draft.items(s).is_some_and(|items|!items.is_empty());
    let has_prompt=has_files || draft.body(s).is_some_and(|edit|!edit.text.trim().is_empty())
        || (matches!(draft,Draft::Chat(_)) && current(s).is_some_and(|t|!t.citations.is_empty()));
    let title=if has_files{"Stash with attachments"}else{"Stash prompt text"};
    let busy=sheet.task.is_some();
    let save=button("stash-save",title,t).gap(7.).h(32.).px(10.).fill(c(if has_prompt{t.selected}else{t.panel}))
        .child(icon("archive",15.,if has_prompt{t.accent}else{t.dim}))
        .child(label(title,13.,550.,if has_prompt{t.text}else{t.dim}))
        .on_press(|s:&mut State,tx:&mut Tx|start(s,None,false,tx));
    let caption=if s.sample{"Sample prompts disappear when you close this window."}
        else if has_prompt{"Restoring saves your current draft and its attachments on this device first."}
        else{"Saved on this device for this profile. Restoring moves a prompt to your draft."};
    let mut panel=col().key("prompt-stash").label("Prompt stash").role("dialog").modal_tx(true,cancel)
        .w(540.).max_w_frac(0.94).max_h((cx.window_height()-28.).max(200.)).scroll(Default::default())
        .gap(12.).padding(17.).radius(13.).border(1.,c(t.border)).fill(c(t.elevated))
        .child(row().w_full().gap(9.).center_y().child(icon("archive",17.,t.accent))
            .child(label("Prompt stash",17.,610.,t.text)).child(spring())
            .child(tool("stash-reload","refresh","Reload prompts",15.,t).on_press(reload))
            .child(tool("stash-close","x","Close prompt stash",15.,t).on_press(cancel)))
        .child(label(caption,13.,410.,t.muted).wrap())
        .child(text_input(&sheet.search,TextStyle::new(13.,420.)).key("stash-search").single_line()
            .label("Search saved prompts").placeholder("Search text or filenames",c(t.dim))
            .on_edit_opt(|s:&mut State|Some(&mut s.chat.prompt.stash.as_mut()?.search))
            .w_full().h(34.).px(10.).center_y().radius(7.).color(c(t.text)).fill(c(t.code)));
    if let Some(page)=&sheet.page{
        let list=col().w_full().max_h((cx.window_height()*0.43).max(100.)).scroll(Default::default())
            .child(rows(sheet,page,t));
        panel=panel.child(if busy{list.inert()}else{list});
    }
    if let Some(error)=&sheet.error{panel=panel.child(label(error,13.,480.,t.error).key("stash-error").wrap_anywhere());}
    let status=if busy{"Working…".into()}else if let Some(page)=&sheet.page{format!("{} / 100",page.entries.len())}else{"".into()};
    panel=panel.child(row().w_full().center_y().gap(8.)
        .child(label(status,12.,460.,t.muted).key("stash-count")).child(spring())
        .child(if busy || !has_prompt || sheet.page.is_none(){save.inert()}else{save}));
    Some(col().pin(Some(0.),Some(0.),Some(0.),Some(0.)).center().fill(c(0x000000).alpha(0.5)).child(panel))
}
