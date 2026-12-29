use super::*;

pub(crate) fn seed(s:&mut State,prompt:String,tx:&mut Tx){
    dialog::start(s,dialog::Kind::Thread,"",tx);
    dialog::seed(s,prompt);
}

fn focus(s:&mut State,key:&str,tx:&mut Tx){
    if !visible(s).panes.iter().any(|id|id==key){return;}
    s.page.clear();
    match key{
        MAIN=>s.dispatch("focus_chat",tx),
        EDITOR=>s.dispatch("focus_editor",tx),
        _ if s.desktop.pane(key).is_some()=>s.ui.focus(key),
        _=>session_layout::attach(s,key,tx),
    }
}

fn cycle(s:&mut State,step:isize,tx:&mut Tx){
    let layout=visible(s);
    if s.page.is_empty() && !s.ui.home && layout.panes.len()>1{
        let i=layout.panes.iter().position(|p|*p==layout.active).unwrap_or_default();
        focus(s,&layout.panes[(i as isize+step).rem_euclid(layout.panes.len() as isize) as usize],tx);
        return;
    }
    recent::begin(s,step<0,tx);
}

pub(super) fn dispatch(s:&mut State,id:&str,tx:&mut Tx)->bool{
    match id {
        name if name.starts_with("pane-pin:")=>{
            let key=&name[9..];
            if can_pin(s) && s.desktop.pane(key).is_some(){
                s.ui.place(key,s.ui.pending_split);
                if pinned(s,key){s.page.clear();tx.request_poll();}
            }
        }
        name if name.starts_with("pane-focus:")=>focus(s,&name[11..],tx),
        "tab.next"|"tab.prev"=>cycle(s,if id=="tab.prev"{-1}else{1},tx),
        "pane.mode"=>s.dispatch(command(s.ui.panes.mode.next()),tx),
        "pane.hide"|"close_tab"=>match visible(s).active.as_str(){
            EDITOR=>s.dispatch("close_editor",tx),
            MAIN if id=="close_tab"=>s.home(None,tx),
            MAIN=>s.notice=Some("The main pane stays open. Use Zoom to focus a different pane.".into()),
            key=>session_layout::remove(s,key,tx),
        },
        "pane.grow"|"pane.shrink"=>{
            let layout=visible(s);
            let window=layout.window();
            if window.panes.len()==2{
                let step=if (id=="pane.grow")==(layout.active==window.panes[0]){5.}else{-5.};
                s.ui.panes.resize(window.ratio+step);
                s.ui.adjusted=true;
            }
        }
        name if name.starts_with("pane.focus") || name.starts_with("pane.move")=>{
            let layout=visible(s);
            let moving=name.starts_with("pane.move");
            let direction=&name[if moving{9}else{10}..];
            if let Some(next)=layout.navigate(direction,moving){
                if moving {
                    s.ui.panes.swap(&layout.active,&next);
                    s.ui.adjusted=true;
                }else{focus(s,&next,tx);}
            }
        }
        name if name.starts_with("tab:")=>{
            if let Some(index)=name[4..].parse::<usize>().ok().and_then(|i|i.checked_sub(1))
                && let Some(key)=visible(s).panes.get(index){focus(s,key,tx);}
        }
        name if name.starts_with("window:") || matches!(name,"window.next"|"window.prev")=>{
            let layout=visible(s);
            let groups=layout.windows();
            if groups.is_empty(){return true;}
            let current=groups.iter().position(|g|g.panes.contains(&layout.active)).unwrap_or_default();
            let index=match name{
                "window.next"=>Some((current+1)%groups.len()),
                "window.prev"=>Some((current+groups.len()-1)%groups.len()),
                _=>name[7..].parse::<usize>().ok().and_then(|i|i.checked_sub(1)),
            };
            if let Some(group)=index.and_then(|i|groups.get(i)) && let Some(pane)=group.panes.first(){
                focus(s,pane,tx);
            }
        }
        "layout.reset"=>{
            session_layout::reset(s,false);
            if s.ui.root_session!=s.active{
                s.active=s.ui.root_session.clone();
                s.reopen(tx);
            }else{restore_connections(s,tx);}
            s.page.clear();
            s.notice=Some("Default workspace restored".into());
        }
        _=>return false,
    }
    true
}
