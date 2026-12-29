use super::*;

pub(super) fn commands(s:&State,draft:Draft)->Vec<OptionRow>{
    let mut list=Vec::new();
    let mut add=|id,description|list.push(OptionRow::command(id,description));
    match draft{
        Draft::Chat(_)=>{
            let (Some(row),Some(thread))=(s.active(),current(s))else{return vec![];};
            if !thread.busy && !matches!(row.driver,None|Some(ChatDriver::Acp)) && models::available(s,"compact"){
                add("compact","Summarize earlier context");
            }
            if fresh::available(s,thread){add("clear","Start fresh on the next message");}
            if plan::allowed(s){add("plan",if thread.plan{"Exit plan mode"}else{"Plan before implementing"});}
            if !thread.busy && thread.pending_choice.is_none(){
                add("model","Switch model or reasoning");
                if !thread.plan && row.access!=Access::Readonly{add("access","Change approval mode");}
            }
            add("attach","Attach files or images");
            add("find","Find in conversation");
            add("stash","Save or restore a prompt");
            add("latest","Jump to latest message");
            if handoff::main_chat(s).is_some(){add("handoff","Hand off to the main chat");}
        }
        Draft::Compose(_)=>{
            for (id,label) in files::choice_commands(s){add(id,label);}
            add("attach","Attach files or images");
            add("stash","Save or restore a prompt");
            if files::can_compare(s){add("compare","Compare models in separate worktrees");}
        }
    }
    list
}

pub(super) fn dispatch(s:&mut State,draft:Draft,id:&str,tx:&mut Tx){
    match id{
        "attach"=>draft.choose(s,tx),
        "stash"=>stash::open(s,draft,tx),
        "compare"=>files::compare(s,tx),
        _ if matches!(draft,Draft::Compose(_))=>files::choose_command(s,id,tx),
        "compact"=>s.chat.menu=Some(Menu::Compact),
        "clear"=>{
            if current(s).is_some_and(|thread|fresh::available(s,thread)){
                current_mut(s).fresh=true;
            }
        }
        "plan"=>{
            let thread=current_mut(s);
            plan::set(thread,!thread.plan);
        }
        "model"=>{s.chat.menu=Some(Menu::Model);models::open(s,tx);}
        "access"=>s.chat.menu=Some(Menu::Access),
        "find"=>conversation::open(s,None,tx),
        "latest"=>scroll_to_end(tx),
        "handoff"=>handoff::open(s,None,tx),
        _=>(),
    }
}
