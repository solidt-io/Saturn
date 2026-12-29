//! Source editing is independent of trust. A draft can be opened or saved
//! before activation. Editing an installed, pinned copy never mutates its lock.
use super::*;
use rune_ui::{col,row,TextEdit,TextStyle,text_input};
use crate::{settings::scripts,style::*};
use saturn_tools::starter::{KINDS,create};
use super::view::control;

#[derive(Default)]
pub(super) struct Workspace{
    pub show:bool,
    name:TextEdit,
    kind:usize,
    source:Option<Source>,
}

struct Source{
    release:Release,
    stamp:String,
    path:String,
    text:TextEdit,
    confirm_close:bool,
}

fn select(s:&mut State,id:&str,path:&str,tx:&mut Tx)->Result<()>{
    let dir=Directory::open(&paths::paths().config.join("extensions"),id)?;
    let release=dir.snapshot()?.release()?;
    ensure!(release.manifest.entry.all().any(|entry|entry==path),"Unknown entry point");
    let text=scripts::editor(release.file(path)?);
    let stamp=dir.stamp()?;
    s.desktop.edit.source=Some(Source{release,stamp,path:path.into(),text,confirm_close:false});
    s.desktop.edit.show=false;
    s.desktop.problem=None;
    tx.focus_when_shown("local-code",false);
    tx.scroll_to("settings-content",0.,0.);
    Ok(())
}

pub(super) fn open(s:&mut State,id:&str,path:&str,tx:&mut Tx){
    if let Err(e)=select(s,id,path,tx){s.desktop.problem=Some(format!("{e:#}"));}
}

fn scaffold(s:&mut State,tx:&mut Tx)->Result<()>{
    let form=&s.desktop.edit;
    let id=form.name.text.trim().to_owned();
    ensure!(!s.desktop.state.builtins.contains(&id),"Choose a unique ID");
    let kind=KINDS[form.kind].0;
    let dir=create(&paths::paths().config,&id,kind)?;
    let entry=match kind{"workflow"=>"workflows.rn","mcp"=>"mcp.rn","provider"=>"provider.rn",_=>"ui.rn"};
    s.desktop.edit.name.clear();
    s.desktop.refresh();
    settings::packages::refresh(s);
    select(s,&id,entry,tx)?;
    s.notice=Some(format!("Source created · {}",dir.display()));
    Ok(())
}

fn save(s:&mut State,tx:&mut Tx){
    let Some(edit)=s.desktop.edit.source.as_mut()else{return;};
    let id=edit.release.manifest.id.clone();
    let result=Directory::open(&paths::paths().config.join("extensions"),&id)
        .and_then(|dir|dir.save_entry(&edit.stamp,&edit.release,&edit.path,&edit.text.text));
    match result{
        Ok(next)=>{
            edit.release=next;
            edit.confirm_close=false;
            s.desktop.refresh();
            settings::packages::refresh(s);
            s.notice=Some("Source saved · Only authorized live edits are applied automatically.".into());
            tx.request_poll();
        }
        Err(e)=>s.desktop.problem=Some(format!("{e:#}")),
    }
}

fn close(s:&mut State,tx:&mut Tx){
    if let Some(edit)=&mut s.desktop.edit.source{
        if edit.text.text!=edit.release.file(&edit.path).unwrap_or_default() && !edit.confirm_close{
            edit.confirm_close=true;
            return;
        }
    }
    s.desktop.edit=Workspace::default();
    s.desktop.problem=None;
    tx.scroll_to("settings-content",0.,0.);
}

pub(super) fn render(s:&State)->Option<El>{
    let t=&s.theme;
    let form=&s.desktop.edit;
    if let Some(edit)=&form.source {
        let id=&edit.release.manifest.id;
        let dirty=edit.text.text!=edit.release.file(&edit.path).unwrap_or_default();
        let mut menu=row().w_full().center_y().gap(8.)
            .child(control(t,"local-edit-back",if edit.confirm_close && dirty{"Discard draft"}else{"Back"},false).on_press(close))
            .child(mono(format!("{id} / {}{}",edit.path,if dirty{"  ·  Unsaved"}else{""}),12.,t.muted).grow(1.).min_w(0.).truncate())
            .child(control(t,"local-edit-save","Save",true).on_press(save));
        if !dirty{
            for path in edit.release.manifest.entry.all().filter(|p|*p!=edit.path){
                let (id,file)=(id.clone(),path.to_owned());
                menu=menu.child(control(t,&format!("local-file-{path}"),path,false)
                    .on_press(move|s:&mut State,tx:&mut Tx|open(s,&id,&file,tx)));
            }
        }
        let editor=scripts::source_editor(t,&edit.text,410.).key("local-code").label("Package source")
            .on_edit(|s:&mut State|&mut s.desktop.edit.source.as_mut().unwrap().text)
            .build(&scripts::source_kit(t))
            .on_key_preview(|s:&mut State,key:&KeyEvent,tx:&mut Tx|{
                if key.is_command('s'){save(s,tx);true}else{false}
            });
        let mut body=col().w_full().gap(10.).child(menu);
        if edit.confirm_close && dirty{
            body=body.child(label("You have unsaved edits. Save them or choose Discard draft to leave.",13.,480.,t.waiting).wrap());
        }
        if let Some(error)=s.desktop.state.errors.get(id){
            body=body.child(label(error,13.,500.,t.error).wrap());
        }
        return Some(body.child(editor).child(label(if edit.release.manifest.entry.daemon(){
            "The daemon and desktop review permissions separately. Open Features to manage the daemon part."
        }else{"Return to the list to install this panel or choose Live edits. Saving here only changes your source."},13.,400.,t.muted).wrap()));
    }
    if !form.show{return None;}
    let mut group=col().w_full().padding(16.).gap(12.).radius(12.).fill(c(t.elevated)).border(1.,c(t.divider))
        .child(label("Start a local Rune package",16.,580.,t.text));
    let mut choices=col().gap(6.);
    for (row_index,kinds) in KINDS.chunks(3).enumerate(){
        let mut line=row().w_full().gap(6.);
        for (i,(kind,title)) in kinds.iter().enumerate(){
            let index=row_index*3+i;
            line=line.child(control(t,&format!("starter-{kind}"),title,index==form.kind)
                .on_press(move|s:&mut State|s.desktop.edit.kind=index));
        }
        choices=choices.child(line);
    }
    group=group.child(choices)
        .child(row().w_full().h(42.).center_y().fill(c(t.side)).radius(9.).px(10.)
            .child(text_input(&form.name,TextStyle::new(13.,450.)).key("starter-id").label("New Rune package ID")
                .single_line().h(34.).grow(1.).min_w(0.).py(8.).color(c(t.text))
                .placeholder("my-panel",c(t.dim)).on_edit(|s:&mut State|&mut s.desktop.edit.name)))
        .child(label("Creates source files under extensions/. Installation and permissions are a separate step.",13.,430.,t.muted).wrap())
        .child(row().w_full().center_y().gap(8.).child(spring())
            .child(control(t,"starter-cancel","Cancel",false).on_press(close))
            .child(control(t,"starter-create","Create source",true).on_press(|s:&mut State,tx:&mut Tx|{
                if let Err(e)=scaffold(s,tx){s.desktop.problem=Some(format!("{e:#}"));}
            })));
    Some(group)
}
