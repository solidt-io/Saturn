//! Launch sheets own their own temporary files. Project changes drop them.
use super::*;
pub(crate) use super::thread::compare::{can_compare,compare};
use crate::chat::attachments::{Attachment, Transfer};

#[derive(Default)]
pub(crate) struct Draft {
    pub(crate) items: Vec<Attachment>,
    pub(crate) format: crate::chat::prompt::Format,
    pub(crate) transfer: Option<Transfer>,
}

pub(crate) fn draft(s: &State) -> Option<&Draft> {
    let d = &s.ui.dialog;
    matches!(d.kind, Kind::Thread | Kind::Side).then_some(&d.files)
}

pub(crate) fn draft_mut(s: &mut State) -> Option<&mut Draft> {
    let d = &mut s.ui.dialog;
    matches!(d.kind, Kind::Thread | Kind::Side).then_some(&mut d.files)
}

pub(crate) fn valid(s: &State, machine: &str) -> bool {
    if let Some(valid)=thread::balance::valid_upload(s,machine){return valid;}
    let d = &s.ui.dialog;
    d.busy
        && d.host == machine
        && d.target.is_some()
        && d.target == drafts::Target::dialog(s, &d.project, &d.id)
}

pub(crate) fn error(s: &mut State, message: String) {
    let d = &mut s.ui.dialog;
    thread::balance::upload_failed(d);
    d.busy = false;
    d.error = Some(message);
}

pub(crate) fn generation(s: &State) -> Option<u64> {
    draft(s).map(|_| s.ui.dialog.generation)
}
pub(crate) fn busy(s: &State) -> bool {
    s.ui.dialog.busy
}
pub(crate) fn attached(s: &mut State) {
    s.ui.dialog.reattach = false;
    s.ui.dialog.error = None;
}

pub(crate) fn images(s: &State) -> bool {
    thread::images(&s.ui.dialog)
}

pub(crate) fn destination(s:&State)->Option<drafts::Target>{
    let d=&s.ui.dialog;
    d.target.as_ref().filter(|target|!d.busy &&
        Some(*target)==drafts::Target::dialog(s,&d.project,&d.id).as_ref()).cloned()
}

pub(crate) fn body(s:&State)->Option<&TextEdit>{
    draft(s).map(|_|&s.ui.dialog.body)
}

pub(crate) fn body_mut(s:&mut State)->Option<&mut TextEdit>{
    draft(s)?;
    Some(&mut s.ui.dialog.body)
}

pub(crate) fn location(s:&State)->Option<(&str,bool)>{
    draft(s)?;
    let d=&s.ui.dialog;
    Some(if d.kind==Kind::Side{(&d.id,true)}else{(&d.project,false)})
}

pub(crate) use thread::slash::{choice_commands,choose_command};
