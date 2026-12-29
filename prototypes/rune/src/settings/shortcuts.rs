//! Editing is an explicit action on the local keys.toml. The daemon checks
//! the original snapshot to prevent two desktop windows overwriting each other.
use super::*;
use saturn_base::protocol::{KeyConfig,CustomAction,CustomBinding};
use saturn_rune::commands::canonical;
use anyhow::{Result,bail,ensure};

pub(super) struct Edit {
    id:String,
    original:KeyConfig,
    label:TextEdit,
    value:TextEdit,
    keys:String,
    kind:Option<CustomAction>,
    recording:bool,
    problem:Option<String>,
    saving:bool,
}
fn custom(id:&str)->Option<usize>{id.strip_prefix("custom:")?.parse().ok()}
fn existing(config:&KeyConfig,id:&str)->Option<String>{
    if let Some(i)=custom(id){return config.custom.get(i).map(|c|c.keys.clone());}
    config.bindings.iter().find(|(k,_)|canonical(k)==id).map(|(_,key)|key.clone())
}

fn start(s:&mut State,id:&str,title:&str,tx:&mut Tx){
    let Some(config)=s.commands.config.as_ref().filter(|_|s.commands.trusted && !s.sample)else{return;};
    if config.error.is_some(){s.settings.error=Some("Repair keys.toml in your editor before changing a binding.".into());return;}
    let current=custom(id).and_then(|i|config.custom.get(i));
    let adding=id=="custom:new";
    s.settings.shortcut=Some(Edit{
        id:id.into(),original:config.clone(),
        label:TextEdit::new(current.map_or(title,|item|item.label.as_str()).to_string()),
        value:TextEdit::new(current.map_or("",|item|item.value.as_str()).to_string()),
        keys:existing(config,id).unwrap_or_default(),
        kind:current.map(|item|item.action).or(adding.then_some(CustomAction::Prompt)),
        recording:false,problem:None,saving:false,
    });
    tx.scroll_to("settings-content",0.,0.);
    tx.focus_when_shown(if adding{"key-label"}else{"key-record"},false);
}

pub(super) fn button_for(s:&State,id:&str,title:&str)->Option<El>{
    if !s.commands.trusted || s.sample || s.commands.config.is_none() ||
        id.starts_with("tab:") || matches!(id,"reload"|"leader"){return None;}
    let (id,title)=(id.to_owned(),title.to_owned());
    let adding=id=="custom:new";
    Some(controls::pill(&s.theme,&format!("key-edit-{id}"),if adding{"Add custom shortcut"}else{"Edit"},false)
        .on_press(move|s:&mut State,tx:&mut Tx|start(s,&id,&title,tx)))
}

fn chord(ev:&KeyEvent,base:Option<char>)->Result<String>{
    let m=ev.mods;
    let ctrl=m.ctrl || !cfg!(target_os="macos") && m.cmd;
    let meta=m.logo || cfg!(target_os="macos") && m.cmd;
    ensure!(ctrl || meta || m.alt || matches!(ev.key,Key::Function(1..=12)),
        "Use Ctrl, Alt or Meta with a key, or F1 through F12.");
    let character=|c:char|match c{' '=>"Space".to_owned(),c=>c.to_ascii_uppercase().to_string()};
    let name=match &ev.key{
        Key::Function(n) if *n<=12=>format!("F{n}"),
        Key::Command(c)=>character(*c),
        Key::Text(text)=>character(base.or_else(||text.chars().next()).ok_or_else(||anyhow::anyhow!("Choose a key"))?),
        Key::Enter|Key::Tab|Key::Backspace|Key::Delete|Key::Up|Key::Down|Key::Left|Key::Right|
        Key::PageUp|Key::PageDown|Key::Home|Key::End|Key::Insert=>format!("{:?}",ev.key),
        _=>bail!("This key cannot be assigned."),
    };
    ensure!(name!="+","Use the base key and Shift to record a plus sign.");
    let mut parts=Vec::new();
    if ctrl{parts.push("Ctrl");}
    if m.alt{parts.push("Alt");}
    if m.shift{parts.push("Shift");}
    if meta{parts.push("Meta");}
    parts.push(&name);
    Ok(parts.join("+"))
}

fn validate(registry:&commands::Registry,id:&str,keys:&str)->Result<()> {
    let candidate=commands::Binding::parse(keys,id)?;
    for binding in &registry.bindings {
        if binding.conflicts(&candidate) && binding.action!=id {
            bail!("{} belongs to {} in {}. Remove that binding first.",keys,binding.action,binding.source);
        }
    }
    Ok(())
}

pub(crate) fn capture(s:&mut State,event:&KeyEvent,tx:&mut Tx)->bool{
    if s.page!="settings" || s.settings.tab!="keyboard"{return false;}
    let Some(edit)=s.settings.shortcut.as_mut()else{return false;};
    if !edit.recording{return false;}
    if event.key==Key::Escape{
        edit.recording=false;
        edit.problem=None;
        return true;
    }
    match chord(event,tx.key_base()).and_then(|keys|{validate(&s.commands,&edit.id,&keys)?;Ok(keys)}){
        Ok(keys)=>{edit.recording=false;edit.problem=None;edit.keys=keys;}
        Err(e)=>edit.problem=Some(e.to_string()),
    }
    tx.instant();
    true
}

#[derive(Clone,Copy,PartialEq,Eq)]
enum Change{Assign,Clear,Reset,Delete}

impl Edit {
    pub(super) fn release_capture(&mut self){ self.recording=false; }
    fn next(&self,registry:&commands::Registry,change:Change)->Result<KeyConfig>{
        ensure!(registry.trusted && registry.config.as_ref()==Some(&self.original),
            "Shortcuts changed while you were editing. Cancel and open the action again.");
        let mut next=self.original.clone();
        let id=self.id.as_str();
        if change==Change::Assign{
            ensure!(!self.keys.is_empty(),"Record a shortcut first.");
            validate(registry,id,&self.keys)?;
        }
        if let Some(action)=self.kind {
            let index=custom(id);
            if change==Change::Delete{
                let Some(i)=index else{bail!("Unknown custom shortcut");};
                ensure!(i<next.custom.len(),"This custom shortcut no longer exists.");
                next.custom.remove(i);
            }else{
                ensure!(change==Change::Assign,"Custom shortcuts are removed or reassigned.");
                let value=self.value.text.trim();
                ensure!(!value.is_empty(),"Enter a value for the shortcut.");
                ensure!(value.len()<=16*1024 && self.label.text.len()<=256,"Shortcut label or value too long.");
                if action==CustomAction::View{
                    ensure!(matches!(value,"terminal"|"sessions"|"forge"|"services"|"usage"|"skills"|"wiki"|"settings"|"tasks"|"bots"|"board"),
                        "Choose terminal, sessions, forge, services, usage, skills, wiki, settings, tasks or bots.");
                }
                let name=self.label.text.trim();
                let item=CustomBinding{label:if name.is_empty(){value}else{name}.into(),keys:self.keys.clone(),action,value:value.into()};
                if let Some(i)=index{
                    ensure!(i<next.custom.len(),"This custom shortcut no longer exists.");
                    next.custom[i]=item;
                }else{next.custom.push(item);}
            }
        }else{
            next.bindings.retain(|name,_|canonical(name)!=id);
            match change{
                Change::Reset=>{},
                Change::Clear=>{next.bindings.insert(id.into(),String::new());}
                Change::Assign=>{next.bindings.insert(id.into(),self.keys.clone());}
                _=>bail!("Unknown binding operation"),
            }
        }
        Ok(next)
    }
}

fn save(s:&mut State,change:Change,tx:&mut Tx){
    let Some(edit)=s.settings.shortcut.as_mut()else{return;};
    if edit.saving || s.sample{return;}
    let next=match edit.next(&s.commands,change){
        Ok(next)=>next,Err(e)=>{edit.problem=Some(e.to_string());return;}
    };
    edit.saving=true;
    edit.problem=None;
    edit.recording=false;
    let params=json!({"expected":edit.original,"bindings":next.bindings,"custom":next.custom});
    s.request("","keys.set",params,move|s,reply,tx|{
        match reply{
            Ok(data)=>{
                commands::keys(s,data);
                s.settings.shortcut=None;
                s.notice=Some("Keyboard shortcuts saved".into());
                tx.scroll_to("settings-content",0.,0.);
            }
            Err(e)=>{
                if let Some(edit)=s.settings.shortcut.as_mut(){
                    edit.saving=false;
                    edit.problem=Some(e);
                }
                s.request("","keys.get",json!({}),|s,r,_|if let Ok(v)=r{commands::keys(s,v);});
                tx.request_poll();
            }
        }
    });
    tx.request_poll();
}

fn field(s:&State,key:&'static str,placeholder:&'static str,edit:&TextEdit)->El{
    let t=&s.theme;
    row().w_full().h(42.).center_y().px(12.).radius(9.).fill(c(t.side))
        .border(1.,c(if edit.focused{t.ink}else{t.border}))
        .child(text_input(edit,TextStyle::new(13.,420.)).key(key).label(placeholder).single_line()
            .h(34.).grow(1.).min_w(0.).py(8.).color(c(t.text))
            .placeholder(placeholder,c(t.dim)).on_edit(move|s:&mut State|{
                let edit=s.settings.shortcut.as_mut().unwrap();
                edit.recording=false;
                if key=="key-label"{&mut edit.label}else{&mut edit.value}
            }))
}

pub(super) fn render(s:&State)->Option<El>{
    let edit=s.settings.shortcut.as_ref()?;
    let t=&s.theme;
    let hint=if edit.recording{"Press a shortcut · Esc to cancel"}
        else if edit.keys.is_empty(){"Record shortcut"}else{&edit.keys};
    let mut body=controls::group(t).key("key-form")
        .child(label(if edit.kind.is_some(){"Custom shortcut"}else{&edit.label.text},17.,600.,t.text))
        .child(mono(if edit.kind.is_some(){"Record a key and choose what it does."}else{&edit.id},12.,t.muted).wrap())
        .child(row().w_full().gap(10.).center_y().child(controls::pill(t,"key-record",hint,true).radius(9.)
            .child(icon("keyboard",15.,t.accent))
            .on_press(|s:&mut State,tx:&mut Tx|{
                if let Some(edit)=&mut s.settings.shortcut{
                    edit.recording=!edit.recording;edit.problem=None;tx.focus("key-record",false);
                }
            }))
            .child(label("Saved in keys.toml for this machine.",13.,400.,t.muted).wrap()));
    if let Some(kind)=edit.kind{
        body=body.child(field(s,"key-label","Display name",&edit.label));
        let mut choices=row().w_full().gap(5.);
        for (action,title) in [(CustomAction::Prompt,"Prompt"),(CustomAction::Test,"Test"),
            (CustomAction::Command,"Command"),(CustomAction::Shell,"Shell"),(CustomAction::View,"View")]{
            choices=choices.child(controls::pill(t,&format!("key-kind-{}",title.to_lowercase()),title,kind==action)
                .px(9.).on_press(move|s:&mut State,_:&mut Tx|if let Some(edit)=&mut s.settings.shortcut{
                    edit.kind=Some(action);edit.recording=false;edit.problem=None;
                }));
        }
        body=body.child(choices).child(field(s,"key-value",match kind{
            CustomAction::Prompt=>"Initial prompt in the new thread dialog",
            CustomAction::Test=>"Configured test name",
            CustomAction::Command=>"Configured command name",
            CustomAction::Shell=>"Command to start in a new shell",
            CustomAction::View=>"View name, for example wiki",
        },&edit.value));
        if kind==CustomAction::Shell{body=body.child(label("Pressing this shortcut will start the command in the active checkout.",12.,500.,t.accent).wrap());}
    }
    if let Some(error)=&edit.problem{body=body.child(label(error,13.,500.,t.error).wrap());}
    let action=|key:&str,title:&str,change:Change|controls::pill(t,key,title,change==Change::Assign)
        .on_press(move|s:&mut State,tx:&mut Tx|save(s,change,tx));
    let mut buttons=row().w_full().gap(7.).center_y();
    if edit.kind.is_none(){
        buttons=buttons.child(action("key-unbind","Unbind",Change::Clear))
            .child(action("key-reset","Use default",Change::Reset));
    }else if custom(&edit.id).is_some(){
        buttons=buttons.child(action("key-delete","Remove",Change::Delete));
    }
    buttons=buttons.child(spring()).child(controls::pill(t,"key-cancel","Cancel",false)
        .on_press(|s:&mut State,_:&mut Tx|s.settings.shortcut=None))
        .child(action("key-save","Save",Change::Assign));
    body=body.child(buttons);
    Some(if edit.saving{body.inert().opacity(0.7)}else{body})
}
