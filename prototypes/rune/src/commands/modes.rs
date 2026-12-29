use super::*;
use rune_ui::{col,row,el};
use crate::style::{label,mono,c};

pub(crate) struct Mode {
    prefix:String,
    pane:String,
    page:String,
    session:Option<String>,
    expires:f64,
    kind:Kind,
    in_code:bool,
}
#[derive(Clone,Copy,PartialEq)]
enum Kind { Leader, Prefix, Windows }

pub(super) fn start(s:&mut State,id:&str,tx:&mut Tx){
    s.commands.navigation.cancel();
    let kind=match id {"leader"=>Kind::Leader,"prefix"=>Kind::Prefix,_=>Kind::Windows};
    if kind!=Kind::Leader && (s.active.is_none() || !s.page.is_empty()){return;}
    s.commands.mode=Some(Mode{prefix:String::new(),page:s.page.clone(),pane:pane(tx).into(),session:s.active.clone(),expires:tx.clock()+5.,kind,in_code:editor::code_focused(tx)});
    tx.wake_after(std::time::Duration::from_secs(5));
}

pub fn tick(s:&mut State,now:f64,_:&mut Tx)->bool{
    if s.commands.mode.as_ref().is_some_and(|m| m.session!=s.active || m.page!=s.page || m.expires<=now || view::overlay_open(s)) {
        s.commands.mode=None;
        return true;
    }
    false
}

fn next(s:&State,mode:&Mode)->Vec<(String,String,String)>{
    let registry=&s.commands;
    let mut keys=BTreeSet::new();
    let mut choices=Vec::new();
    for scope in [mode.pane.as_str(),"workspace"]{
        for b in registry.sequences.iter().filter(|b| b.scope==scope){
            let local=editor::command_label(s,&b.id);
            if saturn_rune::editor::action_id(&b.id).is_some() && (!mode.in_code || local.is_none()){continue;}
            if let Some(keys_left)=b.keys.strip_prefix("<leader>").and_then(|k|k.strip_prefix(&mode.prefix))
                && keys.insert(keys_left.to_owned()){
                let label=local.or_else(||saturn_rune::commands::find(&b.id).map(|a|a.label))
                    .or_else(||registry.status.commands.iter().find(|c|c.id==b.id).map(|c|c.label.as_str())).unwrap_or(&b.id);
                choices.push((keys_left.to_owned(),label.to_owned(),b.id.clone()));
            }
        }
    }
    // Normal mode has a useful map with no user script. A personal prefix
    // owns its entire subtree, so a shorter default cannot swallow it.
    if registry.plain_leader {
        for (seq,id) in navigation::DEFAULTS {
            let Some(rest)=seq.strip_prefix(&mode.prefix) else { continue; };
            let full=format!("<leader>{seq}");
            if registry.overrides.contains(*id) || registry.sequences.iter().any(|b|
                (b.scope==mode.pane || b.scope=="workspace") && (b.keys.starts_with(&full) || full.starts_with(&b.keys))) {continue;}
            if let Some(info)=saturn_rune::commands::find(id) {
                choices.push((rest.into(),info.label.into(),info.id.into()));
            }
        }
    }
    choices.sort();
    choices
}

pub fn feedback(s:&State)->Option<El> {
    let Some(m)=s.commands.mode.as_ref() else { return navigation::feedback(s); };
    let t=&s.theme;
    let (title,rows)=match m.kind {
        Kind::Leader=>(format!("{}  {}",s.commands.leader.as_ref().map_or("Space",|b|b.hint.as_str()),m.prefix),next(s,m)),
        Kind::Prefix=>("Session".into(),vec![
            ("v / -".into(),"Split vertically or horizontally".into(),String::new()),
            ("t  e  s".into(),"Terminal, editor or side chat".into(),String::new()),
            ("1–9  n  ,".into(),"Choose, cycle or rename".into(),String::new()),
        ]),
        Kind::Windows=>("Window mode".into(),vec![
            ("h j k l".into(),"Focus pane · Shift to move".into(),String::new()),
            ("1–9  Tab".into(),"Choose or cycle panes".into(),String::new()),
            ("+  -  Z".into(),"Resize or zoom".into(),String::new()),
            ("T  E  X".into(),"Terminal, editor or hide pane".into(),String::new()),
        ]),
    };
    let mut body=col().key("keys-continuations").w(330.).gap(7.).padding(14.).radius(12.).fill(c(t.panel))
        .border(1.,c(t.divider)).child(row().w_full().center_y()
            .child(mono(&title,13.,t.accent).grow(1.))
            .child(label("Esc to cancel",12.,400.,t.muted)));
    for (keys,text,_) in rows.iter().take(16) {
        body=body.child(row().w_full().center_y().gap(8.).child(mono(if keys==" " {"Space"} else {keys},13.,t.accent).min_w(64.))
            .child(label(text,13.,500.,t.text).min_w(0.).grow(1.).truncate()));
    }
    Some(el().pin(None,None,Some(20.),Some(20.)).child(body))
}

/// Window capture also runs when a modal isolates its element handlers.
pub fn capture(s:&mut State,ev:&KeyEvent,tx:&mut Tx)->bool{
    // Stop remains reachable while a modal owns focus. Bypass workspace
    // dispatch so the gesture does not also dismiss a menu or switch panes.
    if s.media.is_recording()
        && let Some(id @ ("recording.stop" | "recording.keep" | "recording.mark" | "recording.draw")) = s.commands.binding(ev,tx)
    {
        let id=id.to_owned();
        if settings::shortcuts::capture(s,ev,tx){return true;}
        crate::media::dispatch(s,&id,tx);
        tx.request_poll();
        return true;
    }
    navigation::dialog::capture(s,ev,tx)
}

pub fn preview(s:&mut State,ev:&KeyEvent,tx:&mut Tx)->bool{
    if settings::shortcuts::capture(s,ev,tx){return true;}
    if settings::scripts::preview_shortcut(s,ev,tx){return true;}
    if view::dismiss_custom(s,ev,tx){return true;}
    if view::overlay_open(s){s.commands.mode=None;return false;}
    if s.commands.mode.is_none(){
        if navigation::key(s, ev, tx) {return true;}
        let Some(id)=s.commands.binding(ev,tx).map(str::to_owned) else {return false;};
        let prefix=matches!(id.as_str(),"leader"|"prefix"|"windows");
        if prefix {start(s,&id,tx);tx.instant();return true;}
        if id=="nav.normal" || id=="nav.controls" || id=="find.all" {
            s.dispatch(&id,tx); return true;
        }
        if id=="windows.quick" || ev.mods.ctrl && ev.mods.alt && matches!(ev.key,Key::Text(_)) {return false;}
        if matches!(id.as_str(),"reload"|"tab.next"|"tab.prev") || saturn_rune::editor::action_id(&id).is_some() || ev.mods.shift && (ev.mods.ctrl||ev.mods.logo)
            || s.commands.bindings.iter().any(|b|b.action==id && (b.scope!="workspace" || b.source.starts_with("init.") || b.source.starts_with("rune/") || b.source=="keys.toml")) {
            s.dispatch(&id,tx);
            return true;
        }
        return false;
    }
    let mut m=s.commands.mode.take().unwrap();
    tx.instant();
    if ev.key==Key::Escape || m.session!=s.active || m.page!=s.page || m.expires<=tx.clock(){return true;}
    if ev.mods.ctrl || ev.mods.alt || ev.mods.logo || ev.mods.cmd {return false;}
    let typed=match &ev.key{
        Key::Text(s)=>s.to_lowercase(),
        Key::Left=>"h".into(),Key::Right=>"l".into(),Key::Up=>"k".into(),Key::Down=>"j".into(),
        Key::Tab=>"\t".into(),Key::Enter=>return true,Key::Backspace=>{m.prefix.pop();s.commands.mode=Some(m);return true;}
        _=>return true,
    };
    m.expires=tx.clock()+5.;
    tx.wake_after(std::time::Duration::from_secs(5));
    if m.kind==Kind::Leader {
        m.prefix.push_str(&typed);
        let choices=next(s,&m);
        if let Some((_,_,id))=choices.iter().find(|(k,_,_)| k.is_empty()){
            if saturn_rune::editor::action_id(id).is_none() || editor::code_focused(tx) {
                s.dispatch(id,tx);
            }
        }else if !choices.is_empty(){s.commands.mode=Some(m);}
        return true;
    }
    if m.kind==Kind::Prefix {
        match typed.as_str(){
            "v"|"%"|"-" =>{m.prefix=typed;s.commands.mode=Some(m);return true;}
            ","=>{s.dispatch("rename",tx);return true;}
            "p"=>{s.dispatch("snapshots",tx);return true;}
            "c"|"t"|"e"|"s"=>{
                view::prefix(s,&m.prefix,match typed.as_str(){"s"=>"side_chat","e"=>"open_editor",_=>"terminal"},tx);
                return true;
            }
            "n"=>{s.dispatch(if ev.mods.shift{"window.prev"}else{"window.next"},tx);return true;}
            "1"|"2"|"3"|"4"|"5"|"6"|"7"|"8"|"9"=>{s.dispatch(&format!("window:{typed}"),tx);return true;}
            _=>{}
        }
    }
    let id=match typed.as_str(){
        "h"|"j"|"k"|"l"=>format!("pane.{}{}",if ev.mods.shift{"move"}else{"focus"},match typed.as_str(){"h"=>"Left","j"=>"Down","k"=>"Up",_=>"Right"}),
        "1"|"2"|"3"|"4"|"5"|"6"|"7"|"8"|"9"=>format!("tab:{typed}"),
        "+"|"="=>"pane.grow".into(),"-"=>"pane.shrink".into(),
        "n"|"\t"=>"tab.next".into(),"p"=>"tab.prev".into(),"t"=>"terminal".into(),"e"=>"editor".into(),
        "z"=>"zoom".into()," "=>"pane.mode".into(),"x"=>"pane.hide".into(),"q"=>return true,
        _=>String::new(),
    };
    if m.kind==Kind::Windows {s.commands.mode=Some(m);}
    if !id.is_empty(){s.dispatch(&id,tx);}
    true
}
