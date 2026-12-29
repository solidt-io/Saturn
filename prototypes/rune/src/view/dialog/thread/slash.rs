use super::*;

/// Route new-thread commands through the same controls as the launch sheet.
/// Availability can change while a model catalogue is loading.
pub(crate) fn choice_commands(s:&State)->Vec<(&'static str,&'static str)>{
    let d=&s.ui.dialog;
    if d.busy || !matches!(d.kind,Kind::Thread|Kind::Side){return Vec::new();}
    let mut commands=Vec::new();
    let choice=&d.choice;
    let agent=d.agents.iter().find(|a|a.name==choice.agent);
    if d.kind==Kind::Thread && agent.is_some_and(|a|Mode::Plan.supports(a)){
        commands.push(("plan",if choice.plan(){"Exit plan mode"}else{"Plan before implementing"}));
    }
    commands.push(("model","Choose agent and model"));
    if d.kind==Kind::Thread && !choice.plan() && agent.is_some_and(|a|a.chat.is_some()){
        commands.push(("access","Change approval mode"));
    }
    commands
}

pub(crate) fn choose_command(s:&mut State,id:&str,tx:&mut Tx){
    if !choice_commands(s).iter().any(|(name,_)|*name==id){return;}
    let dialog=&mut s.ui.dialog;
    match id{
        "plan"=>{
            let mode=if dialog.choice.plan(){Mode::Chat}else{Mode::Plan};
            mode.choose(dialog);
            tx.focus_when_shown("dialog-input",false);
        }
        "model"=>dialog.choice.picker=Some("agent"),
        "access"=>dialog.choice.picker=Some("access"),
        _=>(),
    }
    tx.request_poll();
}
