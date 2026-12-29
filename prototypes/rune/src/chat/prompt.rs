//! Shared actions for the chat composer, new threads and side chats.
use super::*;
use attachments::{Attachment,Draft};
use crate::view::{drafts,files};

mod stash;
mod token;
mod menu;
mod lists;
mod format;
pub(crate) use format::{Format,compose_tools,compose_toggle};
pub(super) use format::{chat_tools,toggle_chat};
pub(crate) use stash::{visible,modal,compose_button};

#[derive(Default)]
pub(super) struct Controller {
    stash:Option<stash::Sheet>,
    suggestions:Option<menu::Suggestions>,
    ticket:u64,
    sample:Option<std::sync::Arc<tempfile::TempDir>>,
}

pub(crate) fn tick(s:&mut State,tx:&mut Tx)->bool{
    stash::tick(s,tx) | menu::tick(s,tx)
}

pub(super) fn open_stash(s:&mut State,tx:&mut Tx){
    stash::open(s,Draft::Chat(s.chat.generation),tx);
}

pub(super) fn close_menu(s:&mut State){
    s.chat.prompt.suggestions=None;
}

#[derive(Clone,PartialEq,Eq)]
struct Destination {
    draft:Draft,
    target:drafts::Target,
    profile:Option<String>,
}

impl Draft {
    fn destination(self,s:&State)->Option<Destination>{
        let target=match self {
            Draft::Chat(g) if g==s.chat.generation && s.page.is_empty() && files::generation(s).is_none()=>{
                let session=s.active().filter(|r|!r.archived && r.view==SessionView::Chat)?;
                if current(s)?.sending{return None;}
                drafts::Target::chat(s,session)?
            }
            Draft::Compose(g) if files::generation(s)==Some(g)=>files::destination(s)?,
            _=>return None,
        };
        Some(Destination{draft:self,target,profile:s.settings.profiles.active().map(str::to_owned)})
    }

    fn body(self,s:&State)->Option<&TextEdit>{
        match self {
            Draft::Chat(g) if g==s.chat.generation=>Some(&current(s)?.draft),
            Draft::Compose(g) if files::generation(s)==Some(g)=>files::body(s),
            _=>None,
        }
    }

    fn body_mut(self,s:&mut State)->Option<&mut TextEdit>{
        match self {
            Draft::Chat(g) if g==s.chat.generation && current(s).is_some()=>Some(&mut current_mut(s).draft),
            Draft::Compose(g) if files::generation(s)==Some(g) && !files::busy(s)=>files::body_mut(s),
            _=>None,
        }
    }
}

pub(super) fn chat_changed(s:&mut State,tx:&mut Tx){
    menu::changed(s,Draft::Chat(s.chat.generation),tx);
}

pub(crate) fn compose_changed(s:&mut State,tx:&mut Tx){
    if let Some(g)=files::generation(s){menu::changed(s,Draft::Compose(g),tx);}
}

pub(super) fn chat_key(s:&mut State,key:&rune_ui::KeyEvent,tx:&mut Tx)->bool{
    let draft=Draft::Chat(s.chat.generation);
    menu::key(s,key,tx) || format::key(s,draft,key,tx) || history::key(s,key,tx)
}

pub(crate) fn compose_key(s:&mut State,key:&rune_ui::KeyEvent,tx:&mut Tx)->bool{
    if tx.focused()!=Some("dialog-input"){return false;}
    let Some(g)=files::generation(s)else{return false;};
    menu::key(s,key,tx) || format::key(s,Draft::Compose(g),key,tx)
}

pub(super) fn chat_menu(s:&State)->Option<El>{
    menu::render(s,Draft::Chat(s.chat.generation))
}

pub(crate) fn compose_menu(s:&State)->Option<El>{
    menu::render(s,Draft::Compose(files::generation(s)?))
}

/// A send that had to wait may only consume the exact visible draft it
/// started from. Session names and positional host IDs alone are insufficient.
pub(super) struct Receipt{
    target:Destination,
    text:String,
    revision:u64,
    files:Vec<Attachment>,
    pub plan:bool,
    fresh:bool,
    busy:bool,
}
impl Receipt{
    pub fn capture(s:&State)->Option<Self>{
        let target=Draft::Chat(s.chat.generation).destination(s)?;
        let thread=current(s)?;
        Some(Self{target,text:conversation::compose(thread),revision:thread.draft.content_revision(),
            files:thread.attachments.clone(),plan:thread.plan,fresh:thread.fresh,busy:thread.busy})
    }
    pub fn current(&self,s:&State)->bool{
        self.target.draft.destination(s).as_ref()==Some(&self.target) && current(s).is_some_and(|thread|
            self.revision==thread.draft.content_revision() && self.text==conversation::compose(thread) &&
            attachments::same(&thread.attachments,&self.files) && self.plan==thread.plan &&
            self.fresh==thread.fresh && self.busy==thread.busy)
    }
}
