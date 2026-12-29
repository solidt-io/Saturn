//! The installed packages and the agent definitions describe different things.
//! A disabled package remains manageable and never looks like a connected CLI.
use super::*;
use saturn_base::protocol::ChatDriver;

pub(super) struct Report {
    id:String,
    revision:Value,
    result:Option<Reply>,
}

fn check(t:&Appearance,id:&str)->El {
    let name=id.to_owned();
    controls::pill(t,&format!("provider-check-{id}"),"Check setup",false)
        .on_press(move |s:&mut State,tx:&mut Tx|{
            let id=name.clone();
            if s.settings.provider_check.as_ref().is_some_and(|p|p.result.is_none()){return;}
            let revision=packages::catalog(s)["revision"].clone();
            s.settings.provider_check=Some(Report{id:id.clone(),revision:revision.clone(),result:None});
            s.request("","packages.checkProvider",json!({"id":id}),move|s,reply,_|{
                if let Some(report)=&mut s.settings.provider_check && report.id==id && report.revision==revision {
                    report.result=Some(reply);
                }
            });
            tx.request_poll();
        })
}

fn report(s:&State,id:&str,mut group:El)->El {
    let t=&s.theme;
    let Some(check)=s.settings.provider_check.as_ref().filter(|p|p.id==id) else{return group};
    let (text,color)=match &check.result {
        None=>("Validating adapter and looking for its executable…".to_owned(),t.muted),
        Some(Ok(info))=> {
            let program=info["program"].as_str().unwrap_or("the CLI");
            if let Some(path)=info["executable"].as_str(){
                (format!("Adapter passed. Found {program} at {path}. This check didn’t run the program or test your login."),t.idle)
            }else{
                (format!("Adapter passed. Install {program} on this machine and make it available on the daemon’s PATH."),t.waiting)
            }
        },
        Some(Err(e))=>(e.clone(),t.error),
    };
    group=group.child(label(text,12.,450.,color).key(format!("provider-report-{id}")).wrap_anywhere());
    group
}

fn matches(a:&AgentDef,q:&str)->bool{
    a.name.contains(q) || a.models.iter().any(|m|m.to_lowercase().contains(q)) ||
    a.provider.as_ref().is_some_and(|p|p.label.to_lowercase().contains(q) ||
        p.labels.values().any(|l|l.to_lowercase().contains(q)))
}

fn manage(t:&Appearance,id:&str,label:&str)->El{
    let key=id.to_owned();
    controls::pill(t,&format!("provider-manage-{id}"),label,label=="Set up")
        .on_press(move|s:&mut State,tx:&mut Tx|packages::details(s,&key,tx))
}

fn entry(s:&State,a:&AgentDef,q:&str)->El{
    let t=&s.theme;
    let info=a.provider.as_ref();
    let missing=a.installed==Some(false);
    let note=info.and_then(|p|p.message.as_deref());
    let state=if missing{"CLI missing"}else if note.is_some() && a.models.is_empty(){"Needs setup"}else{"Available"};
    let kind=match a.chat{
        Some(ChatDriver::Provider)=>"Rune provider",
        Some(ChatDriver::Acp)=>"ACP",
        Some(_)=>"Chat and terminal",
        None=>"Terminal",
    };
    let tint=if missing || note.is_some(){t.waiting}else{t.idle};
    let name=info.map_or(a.name.as_str(),|p|p.label.as_str());
    let mut line=row().w_full().gap(10.).center_y()
        .child(el().size(35.,35.).radius(10.).center().fill(c(t.bubble))
            .child(icon(if info.is_some(){"sparkle"}else{"terminal"},18.,t.accent)))
        .child(col().w(0.).grow(1.).gap(3.)
            .child(label(name,14.,600.,t.text).truncate())
            .child(label(info.map_or_else(||kind.to_owned(),|p|format!("{kind}  ·  v{}  ·  {}",p.version,a.name)),12.,400.,t.muted).truncate()))
        .child(el().size(6.,6.).radius(3.).fill(c(tint))).child(label(state,12.,500.,tint));
    if info.is_some(){line=line.child(check(t,&a.name)).child(manage(t,&a.name,"Manage"));}
    let mut card=controls::group(t).key(format!("provider-card-{}",a.name)).child(line);
    if let Some(text)=note{
        card=card.child(label(text,13.,450.,t.waiting).wrap_anywhere());
    }
    if let Some(info)=info{
        let caps=[("resume","Resume"),("steer","Steering"),("images","Images"),("approvals","Approvals"),("mcp","MCP"),("usage","Usage")];
        let features=caps.into_iter().filter(|(id,_)|info.has(id)).map(|(_,label)|label).collect::<Vec<_>>().join("    ·    ");
        if !features.is_empty(){
            card=card.child(label(features,12.,500.,t.muted).wrap());
        }
        let mut rows=col().w_full().gap(3.);
        let name_hit=name.to_lowercase().contains(q)||a.name.contains(q);
        for id in &a.models{
            let title=info.labels.get(id).unwrap_or(id);
            if !name_hit && !format!("{id} {title}").to_lowercase().contains(q){continue}
            let mut item=row().w_full().gap(9.).center_y().px(9.).py(8.).radius(7.).fill(c(t.code))
                .child(label(title,13.,550.,t.text).grow(1.).truncate());
            if info.images.get(id)==Some(&true){item=item.child(icon("image",13.,t.accent).label("Supports images"));}
            if id!=title{item=item.child(mono(id,12.,t.muted).shrink().truncate());}
            if let Some(levels)=a.efforts.get(id){
                item=item.child(label(format!("{} levels",levels.len()),11.,450.,t.dim));
            }
            rows=rows.child(item);
        }
        if !a.models.is_empty(){
            card=card.child(col().w_full().max_h(158.).scroll(Default::default()).child(rows));
        }
    } else if !a.models.is_empty(){
        card=card.child(mono(a.models.join("   ·   "),12.,t.muted).wrap());
    }
    report(s,&a.name,card)
}

pub(super) fn render(s:&State)->El{
    let t=&s.theme;
    let ui=&s.settings;
    let q=ui.provider_filter.text.trim().to_lowercase();
    let agents=&ui.agent_defs;
    let mut body=col().w_full().gap(12.)
        .child(row().w_full().center_y().gap(9.)
            .child(row().w(0.).grow(1.).h(36.).px(10.).center_y().gap(7.).radius(9.).fill(c(t.code))
                .child(icon("search",16.,t.dim))
                .child(text_input(&ui.provider_filter,TextStyle::new(13.,400.))
                .key("provider-filter").label("Find a provider or model").single_line()
                .color(c(t.text)).placeholder("Find a provider or model",c(t.dim)).w(0.).grow(1.)
                .on_edit(|s:&mut State|&mut s.settings.provider_filter)))
            .child(controls::pill(t,"providers-refresh",if ui.loading{"Refreshing…"}else{"Refresh models"},false)
                .on_press(|s:&mut State,tx:&mut Tx|{
                    if !s.settings.loading{fetch_providers(s,tx,true);}
                })));
    let mut found=0;
    for p in packages::catalog(s)["packages"].as_array().into_iter().flatten(){
        let meta=&p["manifest"];
        if !meta["provider"].is_object(){continue;}
        let Some(id)=p["id"].as_str() else {continue};
        if agents.iter().any(|a|a.name==id && a.provider.is_some()){continue;}
        let name=meta["name"].as_str().unwrap_or(id);
        let desc=meta["description"].as_str().unwrap_or_default();
        if !format!("{name} {id} {desc}").to_lowercase().contains(&q){continue;}
        let status=if p["installed"]!=true{"Local source"}else if p["enabled"]!=true{"Disabled"}else{"Check configuration"};
        let card=controls::group(t)
            .child(row().w_full().center_y().gap(10.).child(icon("cube",19.,t.accent))
                .child(label(name,14.,600.,t.text).grow(1.).truncate())
                .child(label(status,12.,450.,t.muted)).child(check(t,id)).child(manage(t,id,"Set up")))
            .child(label(desc,13.,400.,t.muted).wrap());
        body=body.child(report(s,id,card));
        found+=1;
    }
    let mut visible:Vec<_>=agents.iter().filter(|a|matches(a,&q)).collect();
    visible.sort_by_key(|a|(a.provider.is_none(),a.installed==Some(false)));
    for agent in visible {found+=1;body=body.child(entry(s,agent,&q));}
    if found==0 && !ui.loading{body=body.child(label("No providers matched your search.",13.,400.,t.muted));}
    body
}
