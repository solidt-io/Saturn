//! Group installations by the host that owns their approval. Two parts of a
//! mixed package can be on different versions and have independent switches.
use super::*;
use saturn_base::protocol::PluginKind;

#[derive(Default,Clone,Copy,PartialEq,Eq)]
enum Filter{
    #[default] All,
    Active,
    Partial,
    Inactive,
    Issues,
}

#[derive(Default)]
pub(super) struct View{
    query:TextEdit,
    filter:Filter,
}

#[derive(Clone,Copy,PartialEq,Eq)]
enum Host{Window,Bar,Daemon,Classic}
impl Host {
    fn key(self)->&'static str {
        match self {Self::Window=>"window",Self::Bar=>"bar",Self::Daemon=>"daemon",Self::Classic=>"classic"}
    }
}

struct Row<'a>{
    host:Host,
    id:&'a str,
    name:&'a str,
    version:&'a str,
    description:&'a str,
    builtin:bool,
    kind:&'a str,
    glyph:&'static str,
    enabled:bool,
    issue:Option<&'a str>,
    replaced:Option<&'a str>,
}

fn rows(s:&State)->Vec<Row<'_>>{
    let mut list=vec![];
    for p in s.desktop.installed(){
        let m=p.manifest;
        let editor=m.entry.editor.is_some();
        list.push(Row{host:Host::Window,id:&m.id,name:&m.name,version:&m.version,description:&m.description,
            builtin:p.builtin,kind:if editor{"Editor"}else{"Rune UI"},glyph:if editor{"pencil"}else{"overview"},
            enabled:p.enabled,issue:p.issue,replaced:p.replaced});
    }
    for p in &s.extensions.packages{
        list.push(Row{host:Host::Bar,id:&p.id,name:&p.name,version:&p.version,description:&p.description,builtin:p.builtin,
            kind:p.slot.label(),glyph:if p.slot==crate::extensions::Slot::Toolbar{"lanes"}else{"rows"},
            enabled:s.extensions.enabled(p),issue:p.error.as_deref().or_else(||s.extensions.issue(p)),replaced:None});
    }
    for p in entries(&catalog(s)["packages"]).filter(|p|p["installed"]==true){
        let m=&p["manifest"];
        let glyph=catalog::glyph(m);
        let kind=if m["provider"].is_object(){"Agent provider"}
            else if m["entry"]["workflows"].is_string(){"Workflows & tools"}
            else if entries(&m["views"]).next().is_some() && m["entry"]["mcp"].is_string(){"Feature & tools"}
            else if m["entry"]["actions"].is_string(){"Commands"}
            else if m["entry"]["mcp"].is_string(){"MCP"}
            else{"Feature"};
        list.push(Row{host:Host::Daemon,id:text(&p["id"]),name:text(&m["name"]),version:text(&m["version"]),
            description:text(&m["description"]),builtin:p["bundled"]==true,kind,glyph,
            enabled:p["enabled"]==true,issue:p["error"].as_str(),replaced:p["replacedBy"].as_str()});
    }
    if let Some(state)=&s.settings.plugins.installed{
        for p in &state.plugins{
            let theme=p.kind==PluginKind::Theme;
            let (kind,glyph)=if theme{("Theme","canvas")}else if p.js{("Classic JS","terminal")}else{("Classic CSS","cube")};
            list.push(Row{host:Host::Classic,id:&p.id,name:&p.name,version:&p.version,description:&p.description,
                builtin:p.builtin,kind,glyph,enabled:p.active && p.error.is_none(),issue:p.error.as_deref(),replaced:None});
        }
    }
    list
}

/// A package with two installations is listed once. Both controls keep
/// their original host, version, diagnostics and independent consent.
struct Entry<'a>{
    primary:Row<'a>,
    window:Option<Row<'a>>,
}

impl Entry<'_>{
    fn state(&self)->Filter{
        if self.window.as_ref().is_some_and(|w|w.enabled!=self.primary.enabled){Filter::Partial}
        else if self.primary.enabled{Filter::Active}else{Filter::Inactive}
    }
    fn issue(&self)->bool{
        self.primary.issue.is_some() || self.window.as_ref().is_some_and(|w|w.issue.is_some() || w.version!=self.primary.version)
    }
    fn matches(&self,filter:Filter,query:&str,title:&str)->bool{
        (match filter{Filter::All=>true,Filter::Issues=>self.issue(),mode=>self.state()==mode})
            && (query.is_empty() || std::iter::once(&self.primary).chain(&self.window).any(|row|
                [row.name,row.id,row.kind,row.description,title].iter().any(|s|s.to_lowercase().contains(query))))
    }
}

fn installations(s:&State)->Vec<Entry<'_>>{
    let mut list=rows(s);
    let mut merged=Vec::new();
    while let Some(primary)=list.pop(){
        let pair=list.iter().position(|row|row.id==primary.id && row.builtin==primary.builtin &&
            matches!((row.host,primary.host),(Host::Window,Host::Daemon)|(Host::Daemon,Host::Window)));
        let mut entry=Entry{primary,window:pair.map(|i|list.swap_remove(i))};
        if let Some(window)=&mut entry.window && window.host==Host::Daemon {
            std::mem::swap(window,&mut entry.primary);
        }
        merged.push(entry);
    }
    merged.sort_by_key(|r|(!r.issue(),r.state()==Filter::Inactive,r.primary.name.to_lowercase()));
    merged
}

fn show(s:&mut State,host:Host,id:&str,tx:&mut Tx){
    match host {
        Host::Daemon=>{select(s,Tab::Features,tx);s.settings.packages.selected=Some(id.to_owned());}
        Host::Window=>{select(s,Tab::Local,tx);s.desktop.inspect(id);}
        Host::Bar|Host::Classic=>{
            select(s,Tab::Desktop,tx);
            s.settings.plugins.query=TextEdit::new(id.to_owned());
        }
    }
}

fn item(s:&State,data:&Row<'_>,compact:bool)->El{
    let t=&s.theme;
    let host=data.host;
    let id=data.id.to_owned();
    let name=if data.name.is_empty(){data.id}else{data.name};
    let (state,tint)=if data.replaced.is_some(){("Replaced",t.waiting)}
        else if data.enabled && host==Host::Classic && data.kind!="Theme"{("Classic only",t.accent)}
        else if data.enabled{("Enabled",t.idle)}
        else{("Disabled",t.dim)};
    let version=if data.version.is_empty(){String::new()}else{format!("  ·  v{}",data.version)};
    let source=if data.builtin{"Included"}else{"Local"};
    let meta=format!("{}  ·  {source}{version}",data.kind);
    let mut info=col().w(0.).grow(1.).gap(3.)
        .child(label(name,14.,600.,t.text).truncate())
        .child(label(meta,12.,430.,t.muted).truncate());
    if let Some(replacement)=data.replaced{
        info=info.child(label(format!("Provided by {replacement}"),12.,500.,t.waiting).wrap());
    }
    if let Some(error)=data.issue{
        info=info.child(label(error,12.,450.,t.error).wrap_anywhere());
    }
    let mut line=row().w_full().center_y().gap(11.).px(10.).py(10.).radius(9.)
        .key(format!("installed-{}-{id}",host.key())).role("button").focusable(true)
        .label(format!("{name} · {} · {state} · {id}",data.kind)).hover(c(t.hover));
    if !compact{
        line=line.child(el().size(34.,34.).radius(9.).center().fill(c(t.bubble)).child(icon(data.glyph,16.,t.accent)));
    }
    line.child(info)
        .child(row().center_y().gap(6.).child(el().size(6.,6.).radius(3.).fill(c(tint))).child(label(state,12.,480.,tint)))
        .child(icon("chev-r",13.,t.dim))
        .on_press(move|s:&mut State,tx:&mut Tx|show(s,host,&id,tx))
}

fn pair(s:&State,daemon:&Row<'_>,window:&Row<'_>,compact:bool)->El {
    let t=&s.theme;
    let mut info=col().min_w(0.).grow(1.).gap(3.);
    let source=if daemon.builtin{"Included"}else{"Local"};
    info=info.child(label(daemon.name,14.,600.,t.text).truncate())
        .child(label(format!("{}  ·  {source}  ·  v{}",daemon.kind,daemon.version),12.,430.,t.muted).truncate());
    if daemon.version!=window.version {
        info=info.child(label(format!("Window uses v{}. Review both versions.",window.version),12.,480.,t.waiting).wrap());
    }
    let mut actions=row().gap(6.).center_y();
    for (row_info,title) in [(window,"Window"),(daemon,"Daemon")] {
        let id=row_info.id.to_owned();
        let host=row_info.host;
        let (state,tint)=if row_info.replaced.is_some(){("Replaced",t.waiting)}
            else if row_info.enabled{("On",t.idle)}else{("Off",t.dim)};
        if let Some(by)=row_info.replaced {
            info=info.child(label(format!("{title} provided by {by}"),12.,480.,t.waiting).wrap_anywhere());
        }
        if let Some(error)=row_info.issue {
            info=info.child(label(format!("{title} · {error}"),12.,450.,t.error).wrap_anywhere());
        }
        actions=actions.child(row().h(30.).gap(6.).px(9.).center_y().radius(8.).fill(c(t.bubble)).hover(c(t.hover))
            .key(format!("installed-{}-{id}",host.key())).role("button").focusable(true)
            .label(format!("{} · {title} · {state} · {id}",row_info.name))
            .child(el().size(6.,6.).radius(3.).fill(c(tint))).child(label(title,12.,500.,t.text))
            .child(label(state,12.,460.,tint))
            .on_press(move|s:&mut State,tx:&mut Tx|show(s,host,&id,tx)));
    }
    let key=format!("installed-pair-{}",daemon.id);
    if compact {
        col().key(key).gap(8.).padding(10.).w_full().child(info).child(actions)
    }else{
        row().key(key).w_full().center_y().gap(11.).padding(10.)
            .child(el().size(34.,34.).radius(9.).center().fill(c(t.bubble)).child(icon(daemon.glyph,16.,t.accent)))
            .child(info).child(actions)
    }
}

pub(super) fn render(s:&State,width:f32)->El{
    let t=&s.theme;
    let ui=&s.settings.packages.overview;
    let list=installations(s);
    let q=ui.query.text.trim().to_lowercase();
    let count=|state|list.iter().filter(|r|r.state()==state).count();
    let issues=list.iter().filter(|r|r.issue()).count();
    let mut top=row().w_full().center_y().gap(8.)
        .child(row().h(36.).radius(9.).px(10.).center_y().w(0.).grow(1.).gap(7.).fill(c(t.code))
            .child(icon("search",16.,t.dim))
            .child(text_input(&ui.query,TextStyle::new(13.,400.)).key("installed-query")
                .label("Search installed plugins").single_line().w(0.).grow(1.)
                .placeholder("Search installed plugins",c(t.dim)).color(c(t.text))
                .on_edit(|s:&mut State|&mut s.settings.packages.overview.query)));
    if !ui.query.text.is_empty(){
        top=top.child(controls::pill(t,"installed-clear","Clear",false)
            .on_press(|s:&mut State|s.settings.packages.overview.query.clear()));
    }
    top=top.child(controls::pill(t,"installed-refresh","Refresh",false)
        .on_press(|s:&mut State,tx:&mut Tx|{plugins::refresh(s);tx.request_poll();}));
    let mut filters=row().w_full().gap(6.).flex_wrap();
    for (state,key,title,n) in [
        (Filter::All,"all","All",list.len()),
        (Filter::Active,"enabled","Enabled",count(Filter::Active)),
        (Filter::Partial,"partial","Partly enabled",count(Filter::Partial)),
        (Filter::Inactive,"disabled","Disabled",count(Filter::Inactive)),
        (Filter::Issues,"issues","Issues",issues),
    ]{
        if matches!(state,Filter::Issues|Filter::Partial) && n==0 && state!=ui.filter{continue;}
        filters=filters.child(controls::pill(t,&format!("installed-{key}"),&format!("{title}  {n}"),ui.filter==state)
            .on_press(move|s:&mut State|s.settings.packages.overview.filter=state));
    }
    let mut body=col().w_full().gap(12.).child(top).child(filters);
    if catalog(s)["recovery"]==true{
        body=body.child(label("Recovery mode is active on the daemon. Desktop plugins remain available on this computer.",13.,450.,t.waiting).wrap());
    }
    if let Some(err)=&s.settings.plugins.error{
        body=body.child(label(err,13.,450.,t.error).wrap());
    }
    let mut shown=0;
    for (hosts,title,detail) in [
        (&[Host::Window,Host::Bar][..],"This window","Editor and Rune UI"),
        (&[Host::Daemon][..],"Daemon","Shared by connected clients"),
        (&[][..],"Window & daemon","Choose either part to manage it"),
        (&[Host::Classic][..],"Themes & classic plugins","JavaScript runs in the classic app"),
    ]{
        let matching=list.iter().filter(|entry|{
            let in_group=if entry.window.is_some(){hosts.is_empty()}else{hosts.contains(&entry.primary.host)};
            in_group && entry.matches(ui.filter,&q,title)
        }).collect::<Vec<_>>();
        if matching.is_empty(){continue;}
        shown+=matching.len();
        let mut header=row().w_full().gap(8.).px(10.).pt(6.).pb(4.).center_y()
            .child(label(title,13.,600.,t.text)).child(label(matching.len().to_string(),12.,500.,t.muted)).child(spring());
        if width>490. {header=header.child(label(detail,12.,400.,t.muted).truncate());}
        let mut group=col().w_full().gap(2.).radius(12.).padding(6.).fill(c(t.elevated)).border(1.,c(t.divider)).child(header);
        for entry in matching{
            group=group.child(match &entry.window{
                Some(window)=>pair(s,&entry.primary,window,width<530.),
                None=>item(s,&entry.primary,width<420.)
            });
        }
        body=body.child(group);
    }
    if shown==0{body=body.child(label("No matching installations.",13.,450.,t.muted));}
    body.child(label("Each installation has its own permissions. Uninstalled source packages are listed in Local code and Features.",12.,410.,t.dim).wrap())
}
