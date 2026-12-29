//! The owner inspects the actual MCP projection for one thread. Configuration
//! never uses a tool socket and never borrows a different machine's session.
use super::*;

#[derive(Default)]
pub(super) struct Workbench {
    pub(super) supported: bool,
    session: Option<String>,
    pending: HashMap<String, usize>,
    serial: u64,
    catalog: Value,
    scope: Option<&'static str>,
    selected: Option<String>,
    show_instructions: bool,
    show_history: bool,
    filter: TextEdit,
    role: TextEdit,
    error: Option<String>,
}

fn owner(s:&State)->Option<&str>{
    s.active().filter(|r|s.machine(&r.id).is_empty()).map(|r|r.id.as_str())
}

pub(crate) fn waiting(s:&State,id:&str)->usize {
    s.settings.packages.mcp.pending.get(id).copied().unwrap_or_default()
}

pub(crate) fn banner(s:&State)->Option<El>{
    let n=waiting(s,owner(s)?);
    let t=&s.theme;
    (n>0).then(||row().w_full().px(14.).py(8.).gap(12.).center_y().fill(c(t.selected))
        .child(icon("lock",16.,t.accent))
        .child(label(format!("MCP approval required  ·  {n} pending"),13.,550.,t.text).grow(1.).truncate())
        .child(controls::pill(t,"mcp-review","Review",false)
        .on_press(|s:&mut State,tx:&mut Tx|open(s,"mcp",tx))))
}

fn update_count(work:&mut Workbench, id:&str, n:usize) {
    if n==0{work.pending.remove(id);}else{work.pending.insert(id.into(),n);}
}

pub(crate) fn load(s:&mut State) {
    let target=owner(s).map(str::to_owned);
    let m=&mut s.settings.packages;
    let w=&mut m.mcp;
    if !w.supported {return;}
    if w.session!=target{
        if m.pending.as_ref().is_some_and(|p|p.method.starts_with("mcp.")){m.pending=None;}
        w.session=target.clone();
        w.scope=None;
        w.role.clear();
        w.filter.clear();
        w.selected=None;
        w.show_history=false;
        w.show_instructions=false;
        w.error=None;
        w.catalog=Value::Null;
    }
    let Some(sid)=target else{return;};
    w.serial=w.serial.wrapping_add(1);
    let (serial,epoch)=(w.serial,m.epoch);
    s.request("", "mcp.inspect",json!({"sessionId":sid}),move |s,r,_|{
        if owner(s)!=Some(sid.as_str()){return;}
        let m=&mut s.settings.packages;
        let w=&mut m.mcp;
        if m.epoch!=epoch || w.serial!=serial {return;}
        match r {
            Ok(data) if data["sessionId"]==sid && data["revision"].is_u64() && data["tools"].is_array()=>{
                update_count(w,&sid,entries(&data["approvals"]).count());
                w.error=None;
                let role=text(&data["role"]);
                if w.catalog.is_null() || w.catalog["role"]!=role{
                    w.role=TextEdit::new(role.to_owned());
                }
                if m.pending.as_ref().is_some_and(|p|
                    p.method.starts_with("mcp.") && p.params["revision"]!=data["revision"]){
                    m.pending=None;
                    m.error=Some("The MCP policy changed. Review the current selection.".into());
                }
                w.catalog=data;
            }
            Err(e)=>w.error=Some(e),
            _=>w.error=Some("Invalid MCP catalog".into()),
        }
    });
}



pub(super) fn event(s:&mut State, data:&Value) {
    if let Some(id)=data["sessionId"].as_str() {
        let known=s.sessions.iter().any(|session|session.id==id && s.machine(id).is_empty());
        if !known{return;}
        if let Some(n)=data["pending"].as_u64(){
            let first=n>0 && waiting(s,id)==0;
            update_count(&mut s.settings.packages.mcp,id,n as usize);
            if first && owner(s)!=Some(id) {
                s.notice=Some("MCP approval requested. Open the thread under Needs you.".into());
            }
        }
        if owner(s)!=Some(id){return;}
    }
    if s.settings.packages.tab==Tab::Mcp && s.page=="settings" && s.settings.tab=="plugins"{
        load(s);
    }
}

pub(super) fn bound(s:&State,params:&Value)->bool{
    let w=&s.settings.packages.mcp;
    w.supported && w.error.is_none() && w.session.is_some() && w.session.as_deref()==owner(s) &&
    w.session.as_deref()==params["sessionId"].as_str() &&
    w.catalog["revision"].as_u64().is_some() && params["revision"]==w.catalog["revision"]
}

fn change_role(s:&mut State,tx:&mut Tx,reset:bool){
    let w=&s.settings.packages.mcp;
    let role=(!reset).then(||w.role.text.trim().to_owned());
    let params=json!({"sessionId":w.session,"revision":w.catalog["revision"],"role":role});
    if !bound(s,&params){return;}
    if role.as_ref().is_some_and(|r|!saturn_rune::package::id(r)){
        s.settings.packages.error=Some("Use a lowercase role name, with optional digits, dots, dashes or underscores.".into());
        return;
    }
    s.settings.packages.pending=Some(Review{
        title:role.map_or("Use the agent’s default role?".into(),|r|format!("Assign the role “{r}”?")),
        detail:format!("This may select a different tool profile for this thread.\nThread   {}\nCurrent role   {}",
            text(&params["sessionId"]),text(&w.catalog["role"])),
        method:"mcp.role",params,destructive:false,
    });
    tx.scroll_to("settings-content",0.,0.);
}

fn preview_text(data:&Value)->String {
    let mut lines=vec![format!("Effective profile   {}   ·   {} scope\nAgent role   {}",
        text(&data["profile"]),text(&data["scope"]),text(&data["role"]))];
    if let Some(err)=data["error"].as_str(){lines.push(err.to_owned());}
    let mut grants=std::collections::BTreeSet::new();
    lines.push(format!("\n{} exposed tools",entries(&data["tools"]).count()));
    for tool in entries(&data["tools"]){
        let mut line=format!("{}   →   {}",text(&tool["name"]),text(&tool["provider"]));
        grants.extend(entries(&tool["grants"]).filter_map(Value::as_str));
        for hook in entries(&tool["hookDetails"]){
            grants.extend(entries(&hook["grants"]).filter_map(Value::as_str));
            line.push_str(&format!("\n    {}   {}",text(&hook["phase"]),text(&hook["provider"])));
        }
        lines.push(line);
    }
    if !grants.is_empty() {lines.push(format!("\nProvider permissions\n{}",grants.into_iter().collect::<Vec<_>>().join(", ")));}
    if let Some(instructions)=data["instructions"].as_str().filter(|s|!s.is_empty()){
        lines.push(format!("\nInstructions on next connection\n{instructions}"));
    }
    lines.join("\n")
}

fn choose(s:&mut State, tx:&mut Tx, profile:Option<String>) {
    let w=&s.settings.packages.mcp;
    let scope=w.scope.unwrap_or("session");
    let params=json!({"sessionId":w.session,"scope":scope,"profile":profile,"revision":w.catalog["revision"]});
    if !bound(s,&params){return;}
    request(s,tx,"mcp.preview",params.clone(),move|s,data,tx|{
        if !bound(s,&params) || data["sessionId"]!=params["sessionId"] || data["revision"]!=params["revision"] {
            s.settings.packages.error=Some("MCP policy changed during preview. Try again.".into());
            return;
        }
        let affects=match scope{
            "project"=>format!("All threads in project {} without a role or thread override.",text(&data["projectId"])),
            "role"=>format!("All “{}” threads in project {} without a thread override.",text(&data["role"]),text(&data["projectId"])),
            _=>format!("Only thread {}.",text(&data["sessionId"])),
        };
        s.settings.packages.pending=Some(Review{
            title:profile.map_or_else(||format!("Clear the {scope} override?"),|p|format!("Use “{p}” for this {scope}?")),
            detail:format!("{affects}\n\n{}",preview_text(&data)),
            method:"mcp.configure",params,destructive:false
        });
        tx.scroll_to("settings-content",0.,0.);
    });
}

fn decide(s:&mut State,tx:&mut Tx,sid:&str,id:&str,allow:bool) {
    let w=&s.settings.packages.mcp;
    if owner(s)!=Some(sid) || w.session.as_deref()!=Some(sid) || w.error.is_some() ||
       !entries(&w.catalog["approvals"]).any(|row| row["id"]==id && row["sessionId"]==sid) {return;}
    request(s,tx,"mcp.decide",json!({"sessionId":sid,"id":id,"allow":allow}),|s,_,tx|{
        load(s);
        tx.request_poll();
    });
}

fn details(value:&Value)->String{
    serde_json::to_string_pretty(value).unwrap_or_default()
}

fn prompt(s:&State,a:&Value)->El{
    let t=&s.theme;
    let id=text(&a["id"]).to_owned();
    let mut controls_row=row().w_full().gap(8.).center_y().child(spring());
    for (allow,choice,name) in [(false,"deny","Deny"),(true,"allow","Allow once")]{
        let id=id.clone();
        let sid=text(&a["sessionId"]).to_owned();
        controls_row=controls_row.child(controls::pill(t,&format!("mcp-{choice}-{id}"),name,allow)
            .on_press(move|s:&mut State,tx:&mut Tx|decide(s,tx,&sid,&id,allow)));
    }
    let title=format!("{}   →   {}",text(&a["tool"]),text(&a["action"]));
    let chain=entries(&a["chain"]).filter_map(Value::as_str).collect::<Vec<_>>().join("   →   ");
    let provider=text(&a["provider"]);
    let path=if chain.is_empty(){provider.to_owned()}else if entries(&a["chain"]).any(|r|r==provider){chain}else{format!("{chain}   →   {provider}")};
    let mut card=controls::group(t).key(format!("mcp-approval-{id}")).border(1.,c(t.ink))
        .child(row().w_full().center_y().gap(8.).child(icon("lock",16.,t.accent))
            .child(label("Approval required",14.,600.,t.text)).child(spring())
            .child(label(text(&a["role"]),12.,500.,t.accent)))
        .child(label(title,15.,600.,t.text).wrap_anywhere())
        .child(mono(path,12.,t.muted).wrap_anywhere());
    for (key,title) in [("arguments","Final arguments"),("preview","Planned action")] {
        if a[key].is_null(){continue;}
        card=card.child(label(title,12.,550.,t.dim))
            .child(col().w_full().max_h(280.).padding(10.).fill(c(t.code)).radius(7.)
                .key(format!("mcp-{key}-{id}")).scroll(ScrollSpec::default())
                .child(mono(details(&a[key]),12.,t.text).wrap_anywhere()));
    }
    card.child(controls_row)
}

fn assignment(s:&State,width:f32)->El{
    let t=&s.theme;
    let w=&s.settings.packages.mcp;
    let field=text_input(&w.role,TextStyle::new(13.,450.)).key("mcp-role").label("Agent role").single_line()
        .h(34.).grow(1.).min_w(0.).px(10.).py(7.).fill(c(t.code)).radius(8.).color(c(t.text))
        .on_edit(|s:&mut State|&mut s.settings.packages.mcp.role);
    let buttons=row().center_y().gap(6.)
        .child(controls::pill(t,"mcp-assign","Set role",true).on_press(|s:&mut State,tx:&mut Tx|change_role(s,tx,false)))
        .child(controls::pill(t,"mcp-default-role","Default",false).on_press(|s:&mut State,tx:&mut Tx|change_role(s,tx,true)));
    let fields=if width<465. {col().w_full().gap(8.).child(row().w_full().child(field)).child(buttons)}
        else{row().w_full().gap(8.).center_y().child(field).child(buttons)};
    let scope=w.scope.unwrap_or("session");
    let mut scopes=row().w_full().gap(6.);
    for (id,name) in [("session","Thread"),("role","Role"),("project","Project")]{
        scopes=scopes.child(controls::pill(t,&format!("mcp-scope-{id}"),name,scope==id)
            .on_press(move|s:&mut State|s.settings.packages.mcp.scope=Some(id)));
    }
    let mut group=controls::group(t)
        .child(label("Agent role",13.,600.,t.text)).child(fields)
        .child(controls::section(t,"Apply a profile","A thread override takes priority over its role and project. Preview the effective tools before saving."))
        .child(scopes);
    for p in entries(&w.catalog["profiles"]){
        let id=text(&p["id"]).to_owned();
        let on=w.catalog["profile"]==id;
        let title=text(&p["label"]);
        let choice=row().w_full().key(format!("mcp-profile-{}",id.replace("/",":"))).role("button").label(format!("Preview {title}"))
            .focusable(true).gap(10.).center_y().px(12.).py(9.).radius(8.)
            .fill(c(if on{t.selected}else{t.side}).alpha(0.7)).hover(c(t.hover))
            .child(icon(if on{"check"}else{"cube"},15.,if on{t.accent}else{t.muted}))
            .child(col().grow(1.).min_w(0.).gap(3.)
                .child(label(title,13.,550.,t.text).truncate())
                .child(mono(&id,11.5,t.dim).truncate()))
            .child(label(if on{"Effective"}else{"Preview"},12.,500.,if on{t.accent}else{t.muted}))
            .on_press(move|s:&mut State,tx:&mut Tx|choose(s,tx,Some(id.clone())));
        group=group.child(choice);
    }
    group.child(row().child(controls::pill(t,"mcp-inherit","Clear override",false)
        .on_press(|s:&mut State,tx:&mut Tx|choose(s,tx,None))))
}

fn tools(s:&State)->El {
    let t=&s.theme;
    let w=&s.settings.packages.mcp;
    let mut group=controls::group(t)
        .child(row().w_full().gap(8.).center_y().h(36.).px(10.).radius(8.).fill(c(t.code))
            .child(icon("search",14.,t.dim))
            .child(text_input(&w.filter,TextStyle::new(13.,450.)).key("mcp-filter").label("Filter agent tools")
                .single_line().h(32.).grow(1.).min_w(0.).py(7.).placeholder("Filter tools or providers…",c(t.dim))
                .color(c(t.text)).on_edit(|s:&mut State|&mut s.settings.packages.mcp.filter)));
    let term=w.filter.text.trim().to_lowercase();
    let mut visible=false;
    for tool in entries(&w.catalog["tools"]){
        let name=text(&tool["name"]).to_owned();
        let provider=text(&tool["provider"]);
        if !term.is_empty() && ![name.as_str(),provider,text(&tool["description"])].iter().any(|v|v.to_lowercase().contains(&term)){continue;}
        visible=true;
        let selected=w.selected.as_ref()==Some(&name);
        let mut line=row().w_full().center_y().gap(8.).px(10.).py(7.).radius(7.).hover(c(t.hover))
            .role("button").key(format!("mcp-tool-{name}")).label(format!("Inspect {name}")).focusable(true)
            .child(mono(&name,13.,if selected{t.accent}else{t.text}).grow(1.).min_w(0.).truncate());
        if tool["replaced"]==true{
            line=line.child(label("Replaced",11.,550.,t.accent));
        }
        let count=entries(&tool["hookDetails"]).count();
        if count>0 {line=line.child(label(format!("{count} hooks"),11.,550.,t.accent));}
        line=line.child(label(provider,12.,400.,t.muted).max_w(230.).truncate())
            .child(icon(if selected{"chev-d"}else{"chev-r"},13.,t.dim))
            .on_press(move|s:&mut State|s.settings.packages.mcp.selected=(!selected).then(||name.clone()));
        group=group.child(line);
        if selected{
            let mut item=col().w_full().gap(8.).padding(12.).fill(c(t.code)).radius(9.)
                .child(label(text(&tool["description"]),13.,400.,t.text).wrap())
                .child(mono(format!("{}   →   {}",provider,tool["action"].as_str().unwrap_or("Rune handler")),12.,t.accent).wrap_anywhere())
                .child(label(format!("Permissions   {}",names(&tool["grants"])),12.,450.,t.muted).wrap());
            for hook in entries(&tool["hookDetails"]){
                item=item.child(label(format!("{}   {}    ·    {}",text(&hook["phase"]),text(&hook["provider"]),names(&hook["grants"])),12.,500.,t.accent).wrap());
            }
            if entries(&tool["routes"]).next().is_some(){item=item.child(mono(format!("Routes   {}",names(&tool["routes"])),12.,t.muted).wrap());}
            if tool["formatter"]==true{item=item.child(label("Custom result formatter",12.,500.,t.muted));}
            group=group.child(item.child(mono(details(&tool["inputSchema"]),12.,t.muted).wrap_anywhere()));
        }
    }
    if visible{group}else{group.child(label(if term.is_empty(){"No tools in this profile."}else{"No matches."},13.,450.,t.muted))}
}

fn activity(s:&State)->El{
    let t=&s.theme;
    let w=&s.settings.packages.mcp;
    let mut history=controls::group(t).child(row().w_full().gap(8.)
        .child(controls::pill(t,"mcp-instructions","Instructions",w.show_instructions)
            .on_press(|s:&mut State|{let w=&mut s.settings.packages.mcp;w.show_instructions=!w.show_instructions;}))
        .child(controls::pill(t,"mcp-history","Activity",w.show_history)
            .on_press(|s:&mut State|{let w=&mut s.settings.packages.mcp;w.show_history=!w.show_history;})));
    if w.show_instructions{
        let text_block=text(&w.catalog["instructions"]);
        history=history.child(label(if text_block.is_empty(){"No instructions."}else{text_block},13.,400.,t.muted).wrap_anywhere());
        for (key,caption,field) in [("resources","Resource","uri"),("prompts","Prompt","description")]{
            for r in entries(&w.catalog[key]){
                history=history.child(label(format!("{caption}   {}  ·  {}",text(&r["name"]),text(&r["provider"])),13.,550.,t.text).wrap())
                    .child(mono(text(&r[field]),12.,t.muted).wrap_anywhere());
            }
        }
    }
    if w.show_history {
        if entries(&w.catalog["audit"]).next().is_none(){history=history.child(label("No tool calls yet.",13.,400.,t.muted));}
        for entry in entries(&w.catalog["audit"]){
            let mut line=col().w_full().gap(4.).radius(8.).fill(c(t.side)).padding(10.)
                .child(row().w_full().gap(6.).center_y()
                    .child(mono(text(&entry["tool"]),13.,t.text).grow(1.).truncate())
                    .child(label(text(&entry["status"]),12.,500.,t.accent)))
                .child(label(format!("{}    ·    {}    ·    {}",text(&entry["provider"]),text(&entry["role"]),text(&entry["profile"])),12.,400.,t.dim).wrap_anywhere());
            for key in ["action","artifact","presentation"]{
                if let Some(value)=entry[key].as_str(){line=line.child(mono(format!("{key}   {value}"),12.,t.muted).wrap_anywhere());}
            }
            history=history.child(line);
        }
    }
    history
}

pub(super) fn render(s:&State,width:f32)->El{
    let t=&s.theme;
    let w=&s.settings.packages.mcp;
    let Some(sid)=owner(s).filter(|id| Some(*id)==w.session.as_deref()) else{
        return controls::group(t).child(controls::section(t,"Agent tools","Open a thread on this machine to inspect its MCP profile."));
    };
    let data=&w.catalog;
    let mut body=col().w_full().gap(12.).child(row().w_full().gap(10.).center_y()
        .child(col().grow(1.).min_w(0.).gap(4.)
            .child(label("Agent tools",16.,600.,t.text))
            .child(label(s.active().map(|row|row.title.as_str()).unwrap_or(sid),13.,400.,t.muted).truncate()))
        .child(controls::pill(t,"mcp-refresh","Refresh",false).on_press(|s:&mut State,tx:&mut Tx|{load(s);tx.request_poll();})));
    if let Some(e)=&w.error{return body.child(label(e,13.,450.,t.error).wrap_anywhere());}
    if data["sessionId"]!=sid{return body.child(label("Loading the effective profile…",13.,450.,t.muted));}
    for approval in entries(&data["approvals"]){body=body.child(prompt(s,approval));}
    let id=text(&data["profile"]);
    let title=entries(&data["profiles"]).find(|p|p["id"]==id).map_or(id,|p|text(&p["label"]));
    body=body.child(row().key("mcp-effective").label(id.to_owned()).w_full().center_y().gap(12.)
        .fill(c(t.selected).alpha(0.65)).padding(14.).radius(12.)
        .child(icon("lock",18.,t.accent))
        .child(col().grow(1.).min_w(0.).gap(5.)
            .child(label(title,15.,600.,t.text).truncate())
            .child(label(format!("{}    ·    {} scope",text(&data["role"]),text(&data["scope"])),12.,450.,t.muted).truncate()))
        .child(label(format!("{} tools",entries(&data["tools"]).count()),13.,600.,t.accent)));
    if data["reconnect"]==true{
        body=body.child(label("A connected agent still has cached instructions or capabilities. Reconnect its MCP client to pick up the changes.",13.,450.,t.accent).wrap());
    }
    if let Some(e)=data["error"].as_str(){body=body.child(label(e,13.,450.,t.error).wrap_anywhere());}
    body.child(assignment(s,width)).child(activity(s)).child(tools(s))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn preview_shows_the_effective_chain_and_both_grants(){
        let text=preview_text(&json!({"role":"reviewer","scope":"role","profile":"team/review",
            "instructions":"Limit to this patch", "tools":[{"provider":"team/read","name":"read",
            "grants":["sessions.read"], "hookDetails":[{"phase":"after","provider":"team/format","grants":["mcp.intercept"]}]}]}));
        for part in ["role scope","team/read","team/format","mcp.intercept","sessions.read","Limit to this patch"] {
            assert!(text.contains(part),"{part} missing");
        }
    }
}
