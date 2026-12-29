use super::*;
use rune_ui::{col,row,el,ScrollSpec};
use style::*;

pub(super) fn control(t:&Appearance,id:&str,title:&str,chosen:bool)->El{
    row().key(id.to_owned()).label(title.to_owned()).role("button").focusable(true).center()
        .h(32.).px(12.).gap(6.).radius(8.).hover(c(t.hover)).fill(c(if chosen{t.selected}else{t.button}))
        .child(label(title,13.,540.,if chosen{t.accent}else{t.text}))
}

fn operation(s:&State,id:&str,kind:Operation,title:&str)->El{
    let manager=&s.desktop;
    let profile=&manager.state.profile;
    let digest=if kind==Operation::Rollback{profile.packages.get(id).and_then(|i|i.previous.as_ref()?.release().ok()).map(|r|r.checksum)}
        else{manager.state.available.get(id).map(|r|r.checksum.clone())}.unwrap_or_default();
    let stamp=manager.state.stamps.get(id).cloned();
    let change=Change{id:id.into(),operation:kind,digest,revision:profile.revision,stamp};
    let review=matches!(kind,Operation::Install|Operation::Develop|Operation::Update|Operation::Rollback|Operation::Forget);
    let key=format!("local-{id}-{}",format!("{kind:?}").to_lowercase());
    control(&s.theme,&key,title,kind==Operation::Install || kind==Operation::Enable)
        .on_press(move|s:&mut State,tx:&mut Tx|{
            if review{
                s.desktop.review=Some(change.clone());
                tx.scroll_to("settings-content",0.,0.);
            }else{s.desktop.request(Some(change.clone()));}
        })
}

fn card(s:&State,id:&str)->El{
    let t=&s.theme;
    let catalog=&s.desktop.state;
    let item=catalog.profile.packages.get(id);
    let installed=catalog.installed.get(id);
    let latest=catalog.available.get(id);
    let Some(r)=installed.or(latest)else{return el();};
    let m=&r.manifest;
    let open=s.desktop.details.as_deref()==Some(id);
    let enabled=item.is_some_and(|p|p.enabled);
    let key=id.to_string();
    let location=if catalog.builtins.contains(id){"Included"}else if item.is_none(){"Local source"}else{"Installed"};
    let local=m.entry.ui.is_some() || m.entry.editor.is_some();
    let kind=if m.entry.editor.is_some(){"Editor"}else if m.entry.ui.is_some(){"Interface"}else if m.entry.provider.is_some(){"Agent provider"}else{"Daemon"};
    let mut name=col().min_w(0.).grow(1.).gap(4.)
        .child(label(&m.name,14.5,600.,t.text).truncate())
        .child(label(format!("{location}  ·  {kind}  ·  v{}",m.version),12.,420.,t.muted).truncate());
    if let Some(p)=item{
        if p.pinned || p.editable {
            name=name.child(label(if p.pinned{"Pinned release"}else{"Live edits enabled"},12.,500.,t.accent));
        }
    }
    let mut header=row().w_full().gap(10.).center_y()
        .child(row().size(36.,36.).radius(10.).center().fill(c(t.bubble)).child(icon(if m.entry.editor.is_some(){"pencil"}else{"overview"},18.,t.accent)))
        .child(name)
        .child(control(t,&format!("local-{id}-info"),"Details",open).on_press(move|s:&mut State|{
            s.desktop.details=(!open).then(||key.clone());
        }));
    header=header.child(if !local {
        let id=id.to_owned();
        control(t,&format!("local-{id}-features"),"Features",false).on_press(move|s:&mut State,tx:&mut Tx|{
            settings::packages::details(s,&id,tx);
        })
    }else if item.is_none() { operation(s,id,Operation::Install,"Install") }
        else if enabled {operation(s,id,Operation::Disable,"Disable")}else{operation(s,id,Operation::Enable,"Enable")});
    let mut card=col().w_full().radius(12.).padding(15.).gap(11.).fill(c(t.elevated)).border(1.,c(t.divider))
        .child(header).child(label(&m.description,13.,400.,t.muted).wrap());
    if let Some(note) = renderer_note(m) {
        card=card.child(label(note,13.,500.,t.waiting).wrap());
    }
    if let Some(other)=catalog.generation.replaced.get(id) {
        card=card.child(label(format!("Replaced by {other} in this profile."),13.,450.,t.waiting).wrap());
    }
    if let Some(problem)=catalog.errors.get(id){card=card.child(label(problem,13.,500.,t.error).wrap());}
    if open{
        card=card.child(mono(format!("{}  ·  {}",m.id,&r.checksum[..12]),12.,t.muted).wrap_anywhere())
            .child(label(m.grants.join("  ·  "),12.,480.,t.accent).wrap());
        let mut actions=row().w_full().gap(7.).center_y();
        if let Some(p)=item{
            if p.pinned {actions=actions.child(operation(s,id,Operation::Unpin,"Unpin"));}
            else{
                actions=actions.child(operation(s,id,Operation::Pin,"Pin"));
                if p.previous.is_some(){actions=actions.child(operation(s,id,Operation::Rollback,"Roll back"));}
                if latest.is_some_and(|new|new.checksum!=r.checksum){actions=actions.child(operation(s,id,Operation::Update,"Review update"));}
            }
        }
        if !catalog.builtins.contains(id){
            if local && item.is_none_or(|p|!p.pinned && !p.editable) && latest.is_some(){actions=actions.child(operation(s,id,Operation::Develop,"Live edits"));}
            if item.is_some(){actions=actions.child(operation(s,id,Operation::Forget,"Uninstall"));}
        }
        card=card.child(actions);
        if !catalog.builtins.contains(id) && let Some(local)=latest{
            let mut edit=row().gap(6.);
            for path in local.manifest.entry.all(){
                let (key,file)=(id.to_owned(),path.to_owned());
                edit=edit.child(control(t,&format!("local-edit-{id}-{file}"),&format!("Edit {path}"),false)
                    .on_press(move|s:&mut State,tx:&mut Tx|super::edit::open(s,&key,&file,tx)));
            }
            card=card.child(edit);
        }
        if !m.replaces.is_empty(){
            card=card.child(label(format!("Replaces in this window  ·  {}",m.replaces.join(", ")),13.,500.,t.waiting).wrap());
        }
        for path in [&m.entry.editor,&m.entry.ui].into_iter().flatten(){
            if let Ok(code)=r.file(path){card=card.child(source(t,path,code));}
        }
    }
    card
}

fn source(t:&Appearance,path:&str,data:&str)->El{
    col().w_full().gap(8.).padding(12.).radius(9.).fill(c(t.side))
        .child(mono(path,12.,t.accent))
        .child(col().h(182.).w_full().scroll(ScrollSpec{stick_bottom:false})
            .child(mono(data,12.,t.text).selectable(true).wrap_anywhere()))
}

fn renderer_note(m:&package::Manifest)->Option<String>{
    if m.supports_renderer("desktop"){return None;}
    let summary=m.fallback.iter().map(|(k,v)|format!("{k} → {v}")).collect::<Vec<_>>().join(", ");
    Some(if summary.is_empty() {
        format!("This package requires {}. No desktop fallback is available.",m.renderers.join(", "))
    } else {
        format!("This package targets {}. Desktop uses {summary} and skips the UI and editor scripts.",m.renderers.join(", "))
    })
}

fn review(s:&State,c:&Change)->El{
    let t=&s.theme;
    let state=&s.desktop.state;
    let removal=c.operation==Operation::Forget;
    let previous=state.profile.packages.get(&c.id).and_then(|i|i.previous.as_ref()?.release().ok());
    let r=if c.operation==Operation::Rollback{previous.as_ref()}else{state.available.get(&c.id)};
    let mut panel=col().w_full().gap(12.).padding(16.).radius(12.).fill(crate::style::c(t.panel))
        .child(label(format!("{} {}?",if removal{"Uninstall"}else{"Trust"},c.id),16.,620.,t.text));
    let reason=if removal{"Removes the desktop snapshot and approval. The source folder, daemon settings and databases stay in place."}
        else if c.operation==Operation::Develop{"Trust local edits to the Rune source for this release. Changes to its manifest, migrations or directory require a new review."}
        else{"Trust this exact desktop release. Its daemon operations and database access need separate approval."};
    panel=panel.child(label(reason,13.,450.,t.muted).wrap());
    let current=c.operation==Operation::Rollback || state.stamps.get(&c.id)==c.stamp.as_ref();
    let mut approved=removal;
    if let Some(r)=r && !removal{
        let m=&r.manifest;
        approved=current && r.checksum==c.digest && (m.supports_renderer("desktop") || !m.fallback.is_empty());
        if let Some(note) = renderer_note(m) {
            panel=panel.child(label(note,13.,500.,t.waiting).wrap());
        }
        panel=panel.child(mono(format!("{}  ·  {}",m.version,&r.checksum[..12]),12.,t.muted))
            .child(label(m.grants.join("   ·   "),13.,500.,t.accent).wrap());
        if !m.replaces.is_empty(){
            panel=panel.child(label(format!("Replaces in this window  ·  {}",m.replaces.join(", ")),13.,500.,t.waiting).wrap());
        }
        for path in [&m.entry.editor,&m.entry.ui].into_iter().flatten(){
            if let Ok(code)=r.file(path){panel=panel.child(source(t,path,code));}
        }
    }
    let mut actions=row().gap(9.).child(control(t,"local-cancel","Cancel",false).on_press(|s:&mut State|s.desktop.review=None));
    if approved{
        actions=actions.child(control(t,"local-confirm",if removal{"Uninstall"}else{"Trust and enable"},true)
            .on_press(|s:&mut State|{let change=s.desktop.review.take();s.desktop.request(change);}));
    }else if !current || r.is_none_or(|r| r.checksum!=c.digest) {
        actions=actions.child(label("Source changed. Review it again.",13.,500.,t.error));
    }
    panel.child(actions)
}

pub(crate) fn render(s:&State)->El{
    let t=&s.theme;
    let manager=&s.desktop;
    let mut list=col().w_full().gap(12.).child(row().w_full().gap(8.).center_y()
        .child(label("Local Rune source",16.,600.,t.text).grow(1.).min_w(0.).truncate())
        .child(control(t,"local-refresh","Refresh",false).on_press(|s:&mut State|s.desktop.refresh())))
        .child(label("This window runs only code approved on this computer. Use Features to grant a package access to the daemon.",13.,420.,t.muted).wrap());
    if manager.bundled || !manager.live{return list.child(label("Bundled preview · Changes are disabled.",13.,450.,t.muted));}
    if let Some(e)=&manager.problem{list=list.child(label(e,13.,500.,t.error).wrap());}
    if let Some(change)=&manager.review{return list.child(review(s,change));}
    if let Some(edit)=super::edit::render(s){return list.child(edit);}
    list=list.child(row().w_full().child(control(t,"local-new","New Rune package",true)
        .on_press(|s:&mut State,tx:&mut Tx|{
            s.desktop.edit.show=true;
            tx.focus_when_shown("starter-id",false);
        })).child(spring()));
    let state=&manager.state;
    let ids=state.profile.packages.keys().chain(state.available.keys()).collect::<BTreeSet<_>>();
    for (id,err) in &state.errors {
        if !ids.contains(id){list=list.child(label(format!("{id} · {err}"),13.,500.,t.error).wrap());}
    }
    if let Some(selected)=manager.details.as_ref().filter(|id|ids.contains(id)){
        list=list.child(card(s,selected));
    }
    for bundled in [false,true] {
        for id in ids.iter().copied().filter(|id|state.builtins.contains(*id)==bundled) {
            if manager.details.as_ref()!=Some(id){list=list.child(card(s,id));}
        }
    }
    if manager.busy{list.inert().opacity(0.7)}else{list}
}
