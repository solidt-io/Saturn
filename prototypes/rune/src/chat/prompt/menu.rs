//! File, skill and conversation references and local slash commands.
//! A lookup belongs to one draft and directory. Editing the search suffix
//! reuses that lookup; changing the target invalidates even a late reply.
use super::*;
use rune_ui::{Key,KeyEvent,Mods};
use saturn_base::protocol::Guide;
use token::{Kind,Token,normalize,rank};

mod actions;
use actions::{commands,dispatch};

#[derive(Clone,Debug)]
enum Choice{
    Insert(String),
    Command(&'static str),
    Thread(String,String),
}

#[derive(Clone)]
struct OptionRow {
    title:String,
    normalized:String,
    detail:String,
    icon:&'static str,
    choice:Choice,
}
impl OptionRow {
    fn new(title:String,detail:String,icon:&'static str,choice:Choice)->Self {
        let normalized=normalize(&title);
        Self{title,normalized,detail,icon,choice}
    }
    fn command(name:&'static str,help:&'static str)->Self{
        Self::new(name.into(),help.into(),"terminal",Choice::Command(name))
    }
}

pub(super) struct Suggestions{
    destination:Destination,
    token:Token,
    ticket:u64,
    loading:bool,
    rows:Vec<OptionRow>,
    filtered:Vec<usize>,
    selected:usize,
}

impl Suggestions {
    fn active(&self,s:&State)->bool{
        let d=self.destination.draft;
        d.body(s).is_some_and(|e|self.token.matches(e)) &&
            d.destination(s).as_ref()==Some(&self.destination) &&
            (self.token.kind!=Kind::Skill || crate::settings::packages::native(s,"skills"))
    }
    fn filter(&mut self){
        let q=&self.token.query;
        let files=matches!(self.token.kind,Kind::File(_));
        let slash=self.token.kind==Kind::Command;
        let mut best:Vec<(usize,usize)>=Vec::with_capacity(41);
        for (i,row) in self.rows.iter().enumerate(){
            if files && q.is_empty() && row.title.contains('/'){continue;}
            let Some(score)=rank(&row.normalized,q).or_else(||
                (slash && normalize(&row.detail).contains(q)).then_some(20)) else{continue};
            let pos=best.partition_point(|(other,j)|*other<score || *other==score &&
                (!files || q.is_empty() || self.rows[*j].normalized<=row.normalized));
            if pos<40{
                best.insert(pos,(score,i));
                best.truncate(40);
            }
            if q.is_empty() && best.len()==40{break;}
        }
        self.filtered=best.into_iter().map(|(_,i)|i).collect();
        self.selected=0;
    }
    fn fill(&mut self,rows:Vec<OptionRow>){
        self.rows=rows;
        self.loading=false;
        self.filter();
    }
}

fn file_rows(path:&str,items:&Value)->Vec<OptionRow>{
    let Some(items)=items.as_array() else{return Vec::new()};
    items.iter().take(50_000).filter_map(|row|{
        let name=row["name"].as_str()?;
        if name.is_empty() || !token::safe_path(name) || name.chars().any(char::is_control) || name.len()>4096{return None;}
        let dir=row["directory"].as_bool()?;
        let reference=if path.is_empty(){name.into()}else{format!("{path}/{name}")};
        let quoted=reference.contains(char::is_whitespace) || reference.contains(['"','@']);
        let insert=if dir && !quoted{format!("@{reference}/")}else if quoted{
            format!("@{} ",json!(reference))
        }else{format!("@{reference} ")};
        Some(OptionRow::new(name.into(),if dir{"Folder  →"}else{"File"}.into(),
            if dir{"folder"}else{"doc"},Choice::Insert(insert)))
    }).collect()
}

fn skills(value:Value)->Vec<OptionRow>{
    let Ok(data)=serde_json::from_value::<Guide>(value)else{return vec![];};
    data.skills.into_iter().filter(|v|!v.name.is_empty() && token::word(&v.name)).map(|skill|{
        let help=if skill.description.trim().is_empty(){"Skill".into()}else{skill.description};
        let insert=format!("${}",skill.name);
        OptionRow::new(skill.name,help,"sparkle",Choice::Insert(format!("{insert} ")))
    }).collect()
}

fn threads(s:&State,draft:Draft)->Vec<OptionRow>{
    let here=match draft{
        Draft::Chat(_)=>s.active.as_deref(),
        Draft::Compose(_)=>files::location(s).filter(|(_,session)|*session).map(|(id,_)|id),
    };
    let mut list=s.sessions.iter().filter(|row|Some(row.id.as_str())!=here && !row.archived && row.view==SessionView::Chat).collect::<Vec<_>>();
    list.sort_by_key(|row|std::cmp::Reverse(row.last_activity));
    list.into_iter().map(|row|{
        let machine=s.machine(&row.id);
        let host=s.machines.iter().find(|m|m.key==machine).map(|m|m.name.as_str()).filter(|v|!v.is_empty()).unwrap_or("Local");
        OptionRow::new(row.title.clone(),format!("Thread · {host}"),"chat",Choice::Thread(row.id.clone(),links::uri(s,row)))
    }).collect()
}

fn receive(s:&mut State,ticket:u64,result:crate::client::Reply,tx:&mut Tx){
    let Some(menu)=s.chat.prompt.suggestions.as_ref().filter(|p|p.ticket==ticket && p.active(s))else{return;};
    let rows=match (&menu.token.kind,result){
        (Kind::File(dir),Ok(value))=>file_rows(dir,&value),
        (Kind::Skill,Ok(value))=>skills(value),
        _=>vec![],
    };
    if let Some(menu)=&mut s.chat.prompt.suggestions {menu.fill(rows);}
    tx.request_poll();
}

fn load(s:&mut State,draft:Draft,ticket:u64,kind:Kind,tx:&mut Tx){
    let Some((id,session))=(match draft {
        Draft::Chat(_)=>s.active.as_deref().map(|id|(id,true)),
        Draft::Compose(_)=>files::location(s),
    })else{return;};
    let machine=s.machine(id).to_owned();
    let (method,args)=match kind{
        Kind::Skill=>("wiki.guide",json!({})),
        Kind::File(path)=>("composer.paths",if session{json!({"sessionId":id,"path":path})}else{json!({"projectId":id,"path":path})}),
        _=>return,
    };
    let host=machine.clone();
    s.request(&machine,method,args.clone(),move|s,result,tx|{
        // Older daemons expose editor.list for existing chat workspaces only.
        if method=="composer.paths" && session && result.as_ref().err().is_some_and(|e|e.to_lowercase().contains("unknown method"))
            && s.chat.prompt.suggestions.as_ref().is_some_and(|m|m.ticket==ticket && m.active(s)){
            s.request(&host,"editor.list",args,move|s,r,tx|receive(s,ticket,r,tx));
            tx.request_poll();
        }else{receive(s,ticket,result,tx);}
    });
    tx.request_poll();
}

pub(super) fn changed(s:&mut State,draft:Draft,tx:&mut Tx){
    let previous=s.chat.prompt.suggestions.take();
    if visible(s){return;}
    let Some(token)=draft.body(s).and_then(Token::from)else{return;};
    let Some(destination)=draft.destination(s) else{return;};
    if token.kind==Kind::Skill && !crate::settings::packages::native(s,"skills"){return;}
    if let Some(mut old)=previous.filter(|p|p.destination==destination && p.token.kind==token.kind &&
        matches!(token.kind,Kind::File(_)|Kind::Skill)){
        if old.token!=token{
            old.token=token;
            old.filter();
        }
        s.chat.prompt.suggestions=Some(old);
        return;
    }
    s.chat.prompt.ticket=s.chat.prompt.ticket.wrapping_add(1);
    let ticket=s.chat.prompt.ticket;
    let kind=token.kind.clone();
    let mut menu=Suggestions{destination,token,ticket,loading:true,rows:vec![],filtered:vec![],selected:0};
    match &kind{
        Kind::Thread=>menu.fill(threads(s,draft)),
        Kind::Command=>menu.fill(commands(s,draft)),
        _=>(),
    }
    let pending=menu.loading;
    s.chat.prompt.suggestions=Some(menu);
    if pending{load(s,draft,ticket,kind,tx);}
}

pub(super) fn tick(s:&mut State,tx:&mut Tx)->bool{
    if s.chat.prompt.suggestions.as_ref().is_some_and(|menu|{
        let focus=tx.focused();
        !menu.active(s) || visible(s) || (focus!=Some(menu.destination.draft.input()) &&
            !focus.is_some_and(|k|k.starts_with("prompt-option-")))
    }){
        s.chat.prompt.suggestions=None;
        return true;
    }
    false
}

fn choose(s:&mut State,ticket:u64,index:usize,tx:&mut Tx){
    let Some(menu)=s.chat.prompt.suggestions.take()else{return;};
    if menu.ticket!=ticket{ s.chat.prompt.suggestions=Some(menu);return; }
    if !menu.active(s){return;}
    let Some(choice)=menu.filtered.get(index).map(|i|&menu.rows[*i].choice)else{return;};
    let draft=menu.destination.draft;
    let (replacement,command)=match choice{
        Choice::Insert(text)=>(text.clone(),None),
        Choice::Thread(id,reference)=>{
            if !s.sessions.iter().any(|r|r.id==*id && !r.archived && r.view==SessionView::Chat && links::uri(s,r)==*reference){return;}
            (format!("{reference} "),None)
        }
        Choice::Command(command)=>{
            if !commands(s,draft).iter().any(|r|r.title==*command){return;}
            (String::new(),Some(*command))
        }
    };
    let Some(edit)=draft.body_mut(s) else{return;};
    edit.set_selection(menu.token.start,edit.focus);
    edit.insert(&replacement);
    tx.focus_when_shown(draft.input(),false);
    if let Some(id)=command{dispatch(s,draft,id,tx);}
    else if replacement.ends_with('/'){changed(s,draft,tx);}
}

pub(super) fn key(s:&mut State,key:&KeyEvent,tx:&mut Tx)->bool{
    let Some(menu)=&s.chat.prompt.suggestions else{return false;};
    if tx.focused()!=Some(menu.destination.draft.input()){return false;}
    if !menu.active(s){s.chat.prompt.suggestions=None;return false;}
    if key.key==Key::Escape{
        s.chat.prompt.suggestions=None;
        return true;
    }
    if key.mods==Mods::NONE{
        let ticket=menu.ticket;
        let n=menu.filtered.len();
        if matches!(key.key,Key::Up|Key::Down) && n>0{
            let next=if key.key==Key::Up{(menu.selected+n-1)%n}else{(menu.selected+1)%n};
            s.chat.prompt.suggestions.as_mut().unwrap().selected=next;
            tx.scroll_into_view(format!("prompt-option-{next}"));
            return true;
        }
        if matches!(key.key,Key::Enter|Key::Tab){
            if menu.loading{return true;}
            if n>0{
                choose(s,ticket,menu.selected,tx);
                return true;
            }
        }
    }
    if matches!(key.key,Key::Home|Key::End|Key::Left|Key::Right|Key::Enter|Key::Tab){
        s.chat.prompt.suggestions=None;
    }
    false
}

pub(super) fn render(s:&State,draft:Draft)->Option<El>{
    let popup=s.chat.prompt.suggestions.as_ref().filter(|m|m.destination.draft==draft)?;
    if popup.filtered.is_empty() && !popup.loading{return None;}
    let t=&s.theme;
    let prefix=match popup.token.kind{Kind::Skill=>"$",Kind::Command=>"/",_=>""};
    let mut list=col().w_full().gap(1.);
    let ticket=popup.ticket;
    if popup.loading{list=list.child(label("Loading suggestions…",12.,440.,t.muted).padding(6.));}
    for (i,j) in popup.filtered.iter().copied().enumerate(){
        let item=&popup.rows[j];
        let title=format!("{prefix}{}",item.title);
        let selected=i==popup.selected;
        list=list.child(row().key(format!("prompt-option-{i}")).role("option").label(format!("{title} · {}",item.detail))
            .focusable(true).w_full().center_y().gap(8.).px(9.).h(31.).radius(6.)
            .fill(c(if selected{t.selected}else{t.panel})).hover(c(t.hover))
            .child(icon(item.icon,14.,if selected{t.accent}else{t.muted}))
            .child(label(title,13.,550.,t.text).min_w(0.).grow(1.).truncate())
            .child(label(&item.detail,12.,430.,t.muted).min_w(0.).max_w_frac(0.55).shrink().truncate())
            .on_press(move|s:&mut State,tx:&mut Tx|choose(s,ticket,i,tx)));
    }
    Some(col().w_full().key("prompt-options").role("listbox").label("Message suggestions")
        .radius(10.).padding(5.).border(1.,c(t.border)).fill(c(t.panel))
        .child(col().w_full().max_h(165.).scroll(Default::default()).child(list)))
}
