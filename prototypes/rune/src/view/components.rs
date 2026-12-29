//! Render a previously validated component description. Input values are local
//! to the window and the resource that owns the component. A view reads live
//! selectors without running a VM in the renderer.
use super::*;
use rune_ui::{TextEdit, TextStyle, ScrollSpec, text_input};
use saturn_rune::ui::{Component,Widget};
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Components{
    pub declared:BTreeMap<String,Component>,
    pub fallbacks:Vec<String>,
    inputs:HashMap<String,TextEdit>,
    tabs:HashMap<String,usize>,
    menu:Option<String>,
    pub tests:Vec<saturn_base::protocol::TestRun>,
    tests_rev:u64,
    tests_target:Option<String>,
    reads_tests:bool,
}

fn get<'a>(s:&'a State,name:&str)->Option<&'a Component>{
    s.ui.parts.declared.get(name).or_else(||s.desktop.component(name))
}

pub(crate) fn disabled(s:&State,name:&str)->bool{
    get(s,name).is_some_and(|c|c.content.is_none())
}

pub(crate) fn wraps(s:&State,name:&str)->bool{
    let Some(c)=get(s,name) else{return true;};
    let mut native=false;
    if let Some(node)=&c.content{node.walk(&mut |n|native|=matches!(n,Node::Widget(Widget::Native)));}
    native
}

pub(crate) fn decorate(s:&State,name:&str,native:El)->El {
    decorate_text(s,name,native,"","","")
}

pub(crate) fn decorate_text(s:&State,name:&str,native:El,instance:&str,role:&str,text:&str)->El {
    let Some(provider)=get(s,name)else{return native;};
    let Some(node)=&provider.content else{return el();};
    if matches!(node,Node::Widget(Widget::Native)){return native;}
    let origin=provider.source.rsplit_once(':').filter(|(_,n)|n.parse::<u32>().is_ok()).map_or(provider.source.as_str(),|(path,_)|path);
    let scope=format!("{}:{origin}:{name}:{instance}",s.active.as_deref().unwrap_or("home"));
    let mut r=Renderer{scope:&scope,role,text,native:Some(native),..Default::default()};
    let content=r.node(s,node).unwrap_or_else(el);
    if saturn_rune::ui::SURFACES.iter().any(|spec|spec.id==name && spec.page()) ||
        matches!(name,"sidebar"|"terminal"|"editor"|"chat"|"browser"|"inspector"|"root"|"settings"|"splits"|"panel"){
        content.w_full().h_full().min_w(0.).min_h(0.)
    }else{content}
}

pub(crate) fn overlay(s:&State,name:&str,native:El)->El {
    let panel=decorate(s,name,native);
    if wraps(s,name) || disabled(s,name){return panel;}
    let t=&s.theme;
    let close=|s:&mut State,_:&mut Tx|{s.ui.menu=None;s.ui.palette.open=false;};
    col().pin(Some(0.),Some(0.),Some(0.),Some(0.)).items_center().pt(80.)
        .fill(c(0x000000).alpha(0.52))
        .child(col().key(if name=="menu"{"action-menu"}else{"palette-search"})
            .label(name.to_string()).role("dialog").modal_tx(true,close)
            .focusable(true).w_full().max_w(600.).radius(12.).padding(14.).gap(8.)
            .fill(c(t.elevated)).border(1.,c(t.divider))
            .child(row().w_full().child(spring()).child(row().key("component-dismiss").role("button")
                .label("Close").size(30.,30.).center().focusable(true).child(icon("x",14.,t.muted)).on_press(close)))
            .child(panel))
}

pub(crate) fn active(s:&State,name:&str)->bool{get(s,name).is_some()}

pub(crate) fn root_widget(s:&State,node:&Node)->Option<El>{
    Renderer{scope:"layout",..Default::default()}.node(s,node)
}

pub(crate) fn panel(s:&State,id:&str,rows:&[Value],node:&Node)->El {
    let owner=scope(s,id);
    Renderer{scope:&owner,rows,..Default::default()}.node(s,node).unwrap_or_else(el)
}

pub(crate) fn scope(s:&State,id:&str)->String{
    let provider=s.desktop.panel_owner(id).unwrap_or_default();
    format!("panel:{provider}:{id}:{}",s.active.as_deref().unwrap_or("home"))
}

pub(crate) fn clear(s:&mut State,scope:&str,inputs:&[(String,String)]){
    for (key,sent) in inputs {
        if let Some(edit)=s.ui.parts.inputs.get_mut(&format!("{scope}:{key}")) && edit.text==*sent {
            edit.clear();
        }
    }
}

pub(crate) fn refresh(s:&mut State, tx:&mut Tx, force:bool){
    let target=s.ui.parts.reads_tests.then(||s.active.clone()).flatten();
    if !force && target==s.ui.parts.tests_target {return;}
    s.ui.parts.tests_rev=s.ui.parts.tests_rev.wrapping_add(1);
    let rev=s.ui.parts.tests_rev;
    if target!=s.ui.parts.tests_target{s.ui.parts.tests.clear();}
    s.ui.parts.tests_target=target.clone();
    if let Some(id)=target{
        let machine=s.machine(&id).to_owned();
        s.request(&machine,"tests.list",json!({"sessionId":id}),move|s,r,_|{
            if s.ui.parts.tests_rev==rev && s.active.as_ref()==Some(&id) &&
                let Ok(tests)=r.and_then(|v|serde_json::from_value::<Vec<saturn_base::protocol::TestRun>>(v).map_err(|e|e.to_string())){
                s.ui.parts.tests=tests;
                s.ui.parts.tests.truncate(50);
            }
        });
        tx.request_poll();
    }
}

pub(crate) fn subscribe(s:&mut State){
    let wanted=s.root.selectors().contains("tests") ||
        saturn_rune::ui::SURFACES.iter().any(|a|get(s,a.id).and_then(|c|c.content.as_ref()).is_some_and(|node|node.selectors().contains("tests")));
    s.ui.parts.reads_tests=wanted;
}

#[derive(Default)]
struct Renderer<'a> {
    scope:&'a str,
    native:Option<El>,
    text:&'a str,
    role:&'a str,
    rows:&'a [Value],
    record:Option<&'a Value>,
    count:usize,
}

fn display(value:&Value)->String{
    match value{
        Value::String(s)=>s.clone(),Value::Null=>String::new(),value=>value.to_string()
    }
}

impl Renderer<'_>{
    fn read(&self,s:&State,key:&str)->Value {
        let session=s.active();
        match key{
            "message.text"=>json!(self.text),"message.role"=>json!(self.role),
            "project"=>json!(s.field(Field::Project)),
            "thread"=>json!(s.field(Field::Thread)),
            "session"=>json!(session.map(|s|&s.id)),
            "machine"=>json!(s.field(Field::Machine)),
            "branch"=>json!(s.field(Field::Branch)),
            "agent"=>json!(s.field(Field::Agent)),
            "model"=>json!(s.field(Field::Model)),
            "connection"=>json!(s.field(Field::Connection)),
            "online"=>json!(s.field(Field::Connection)=="online"),
            "status"=>json!(s.field(Field::Status)),
            "view"=>json!(s.field(Field::View)),
            "pending"=>json!(s.waiting.len()),
            "draft"|"usage"=>chat::selector(s,key),
            "tests"=>json!(s.ui.parts.tests.len()),
            "editor.path"=>json!(editor::current_path(s)),
            key if key.starts_with("browser.")=>browser::selector(s,key),
            "rows"=>json!(self.rows.len()),"empty"=>json!(self.rows.is_empty()),
            key if key.starts_with("item.")=>self.record.map_or(Value::Null,|v|v[&key[5..]].clone()),
            key if key.starts_with("row.")=>key[4..].parse::<usize>().ok().and_then(|n|self.record?.get(n)).cloned().unwrap_or_default(),
            key if key.starts_with("input.")=>s.ui.parts.inputs.get(&format!("{}:{}",&self.scope,&key[6..])).map_or(json!(""),|t|json!(t.text)),
            key if key.starts_with("literal.")=>json!(&key[8..]),
            _=>Value::Null,
        }
    }

    fn list(&self,s:&State,id:&str,source:&str,item:&Node)->El{
        let key=format!("{}:{id}",self.scope);
        let mut list=col().key(key.clone()).role("list").label(id.to_owned()).w_full().min_h(0.).grow(1.)
            .gap(4.).scroll(ScrollSpec{stick_bottom:false});
        let owned;
        let items=match source{
            "sessions"=>{owned=sidebar::visible(s).into_iter().take(400).filter_map(|id|s.sessions.iter().find(|row|row.id==id))
                .map(|r|json!({"id":r.id,"name":r.title,"branch":r.branch})).collect::<Vec<_>>(); &owned},
            "projects"=>{owned=s.projects.iter().take(400).map(|p|json!({"id":p.id,"name":p.name})).collect::<Vec<_>>(); &owned},
            "tests"=>{owned=s.ui.parts.tests.iter().map(|r|json!({"id":r.id,"name":r.name,"status":r.status})).collect::<Vec<_>>(); &owned},
            _=>self.rows,
        };
        let t=&s.theme;
        for (i,v) in items.iter().take(400).enumerate(){
            let ident=v["id"].as_str().map_or_else(||i.to_string(),str::to_owned);
            let name=v["name"].as_str().unwrap_or("");
            let path=format!("{key}:{ident}");
            let mut r=Renderer{scope:self.scope,record:Some(v),rows:self.rows,count:(i+1)*256,..Default::default()};
            let Some(content)=r.node(s,item)else{continue;};
            let on=source=="sessions" && Some(&ident)==s.active.as_ref();
            let mut line=row().w_full().min_h(36.).radius(8.).px(10.).py(6.).gap(8.).center_y()
                .fill(c(if on{t.selected}else{t.panel}).alpha(if on{1.}else{0.56})).child(content);
            if matches!(source,"sessions"|"projects"){
                let action=format!("{}:{ident}",if source=="sessions"{"open"}else{"project"});
                line=line.role("button").label(name.to_string()).focusable(true).hover(c(t.hover))
                    .on_press(move|s:&mut State,tx:&mut Tx|s.dispatch(&action,tx));
            }else{line=line.role("listitem");}
            list=list.child(line.key(path));
        }
        list
    }

    fn node(&mut self,s:&State,node:&Node)->Option<El>{
        self.count+=1;
        let key=format!("{}:{}",self.scope,self.count);
        let t=&s.theme;
        Some(match node {
            Node::Row(children)|Node::Column(children)=>{
                let row_axis=matches!(node,Node::Row(_));
                let mut group=if row_axis{row().center_y().gap(9.)}else{col().gap(9.)};
                for child in children{
                    if let Some(content)=self.node(s,child){group=group.child(content);}
                }
                group.w_full().min_w(0.).min_h(0.)
            }
            Node::Width(width,child)=>self.node(s,child)?.w(*width as f32),
            Node::Widget(widget)=>match widget{
                Widget::Native=>self.native.take()?,
                Widget::Markdown(field)=>{
                    let value=self.read(s,field);
                    if value.is_null(){return None;}
                    chat::markdown(&display(&value),&format!("md-{key}"),s)
                }
                Widget::Style{name,child}=>{
                    let value=||match child.as_ref(){
                        Node::Text(s)=>Some(s.clone()),
                        Node::Widget(Widget::Read(selector))=>{
                            if selector=="message.role" {
                                return Some(match self.role {
                                    "user"=>"You","assistant"=>"Assistant","tool"=>"Tool","reasoning"=>"Thinking",other=>other,
                                }.to_string());
                            }
                            let v=self.read(s,selector);
                            (!v.is_null()).then(||display(&v))
                        }
                        _=>None,
                    };
                    match name.as_str(){
                        "heading"=>label(value()?,15.,620.,t.text).min_w(0.).wrap(),
                        "muted"=>label(value()?,13.,430.,t.muted).min_w(0.).wrap(),
                        "caption"=>label(value()?,11.5,560.,t.dim).min_w(0.).truncate(),
                        "accent"=>label(value()?,13.,590.,t.accent).min_w(0.).wrap(),
                        "mono"=>crate::style::mono(value()?,t.code_font,t.muted).min_w(0.).wrap_anywhere(),
                        "pill"=>row().center_y().h(23.).px(9.).radius(12.).fill(c(t.selected))
                            .child(label(value()?,11.5,550.,t.accent).truncate()),
                        "rail"=>self.node(s,child)?.fill(c(t.side)).px(12.).py(14.).gap(12.).border_sides([0.,1.,0.,0.],c(t.divider)),
                        "inset"=>self.node(s,child)?.px(16.).py(8.),
                        "bar"=>self.node(s,child)?.px(15.).py(5.).fill(c(t.side)).border_sides([1.,0.,0.,0.],c(t.divider)),
                        "section"=>self.node(s,child)?.pt(9.).pb(4.).gap(10.),
                        "card"=>self.node(s,child)?.padding(14.).radius(10.).fill(c(t.elevated)).border(1.,c(t.divider)),
                        _=>return None,
                    }
                }
                Widget::Named{id,name,child}=>self.node(s,child)?.key(format!("{}:{id}",self.scope)).label(name.clone()),
                Widget::Input{id,placeholder}=>{
                    let id=format!("{}:{id}",self.scope);
                    let empty=TextEdit::default();
                    let text=s.ui.parts.inputs.get(&id).unwrap_or(&empty);
                    text_input(text,TextStyle::new(13.,400.)).key(id.clone()).role("textbox").label(placeholder.clone())
                        .h(37.).min_h(37.).max_h(37.).px(11.).py(8.).radius(8.).min_w(54.).grow(1.).single_line().color(c(t.text))
                        .placeholder(placeholder,c(t.dim)).fill(c(t.side)).border(1.,c(if text.focused{t.ink}else{t.border}))
                        .on_edit(move|s:&mut State|s.ui.parts.inputs.entry(id.clone()).or_default())
                }
                Widget::Read(key)=>{
                    let value=self.read(s,key);
                    if value.is_null(){return None;}
                    label(display(&value),if key=="message.text"{t.chat_font}else{t.sidebar_font},450.,t.text).min_w(0.).shrink().wrap().selectable(true)
                }
                Widget::Visible{selector,child}=>{
                    let v=self.read(s,selector);
                    if v.is_null() || v==false || v=="" || v==0 {return None;}
                    self.node(s,child)?
                }
                Widget::Selected{action,child}=>{
                    let node=self.node(s,child)?;
                    if saturn_rune::commands::target(action)==s.page {node.fill(c(t.selected))}else{node}
                }
                Widget::Menu{id,title,items}=>{
                    let k=format!("{}:{id}",self.scope);
                    let on=s.ui.parts.menu.as_ref()==Some(&k);
                    let mut group=col().key(k.clone()).gap(6.).child(row().key(format!("{k}:toggle")).label(title.clone())
                        .role("button").focusable(true).center_y().h(32.).gap(6.).px(9.).radius(7.).fill(c(t.button))
                        .child(label(title,13.,500.,t.text)).child(icon(if on{"chev-d"}else{"chev-r"},12.,t.muted))
                        .on_press(move|s:&mut State|s.ui.parts.menu=(!on).then(||k.clone())));
                    if on{group=group.child(self.node(s,items)?);}
                    group
                }
                Widget::Tabs{id,titles,pages}=>{
                    let k=format!("{}:{id}",self.scope);
                    let index=s.ui.parts.tabs.get(&k).copied().unwrap_or(0).min(pages.len()-1);
                    let mut tabs=row().w_full().gap(5.).role("tablist").label(id.clone());
                    for (n,title) in titles.iter().enumerate(){
                        let target=k.clone();
                        tabs=tabs.child(row().key(format!("{k}:{n}")).label(title.clone()).role("tab").focusable(true)
                            .center().px(10.).h(30.).radius(8.).hover(c(t.hover)).fill(c(if n==index{t.selected}else{t.panel}))
                            .child(label(title,13.,500.,t.text)).on_press(move|s:&mut State|{s.ui.parts.tabs.insert(target.clone(),n);}));
                    }
                    col().key(k).gap(8.).w_full().min_h(0.).grow(1.).child(tabs).child(self.node(s,&pages[index])?)
                }
                Widget::Stack{id,children}=>{
                    let mut stack=col().key(format!("{}:{id}",self.scope)).w_full().min_h(0.).grow(1.);
                    for (i,child) in children.iter().enumerate(){
                        if let Some(content)=self.node(s,child){
                            stack=stack.child(if i==0{content}else{content.pin(Some(0.),Some(0.),Some(0.),Some(0.))});
                        }
                    }
                    stack
                }
                Widget::List{id,selector,item}=>self.list(s,id,selector,item),
                Widget::Panel{body,..}=>self.node(s,body)?,
                Widget::Submit{label:title,command,fields}=>{
                    let args=fields.iter().map(|(name,v)|(name.clone(),self.read(s,v))).collect::<serde_json::Map<_,_>>();
                    let inputs=fields.iter().filter_map(|(name,key)|Some((
                        key.strip_prefix("input.")?.to_owned(),args.get(name)?.as_str()?.to_owned()
                    ))).collect::<Vec<_>>();
                    let valid=args.values().all(|v|!v.is_null() && !v.as_str().is_some_and(|s|s.trim().is_empty()));
                    let command=command.clone();
                    let scope=self.scope.to_string();
                    let revision=s.desktop.revision();
                    let control=row().key(format!("submit-{key}")).label(title.clone()).role("button").focusable(true)
                        .center().h(34.).px(13.).radius(8.).fill(c(t.selected)).hover(c(t.hover))
                        .child(label(title,13.,550.,t.accent))
                        .on_press(move |s:&mut State,tx:&mut Tx|desktop::submit(s,revision,&scope,&command,Value::Object(args.clone()),inputs.clone(),tx));
                    if valid{control}else{control.inert().opacity(0.52)}
                }
            },
            Node::Button{label:title,action}=>{
                let action=action.clone();
                row().key(key).label(title.clone()).role("button").focusable(true).center().px(11.).h(30.).radius(8.).fill(c(t.button))
                    .hover(c(t.hover)).child(label(title,13.,520.,t.text))
                    .on_press(move|s:&mut State,tx:&mut Tx|{
                        if !wraps(s,"palette"){s.ui.palette.open=false;}
                        s.invoke(action.clone(),tx)
                    })
            }
            Node::Slot(_)=>return None,
            leaf=>scripted::item(s,leaf,f32::MAX,None)?,
        })
    }
}
