//! Describe the effective UI tree and key registry. No compilation or
//! provider callbacks are needed to open or search the inspector.
use super::*;
use crate::view::components;
use saturn_rune::{
    commands::canonical,
    ui::{Node, Surface, Widget, SURFACES},
};
use std::collections::BTreeSet;

#[derive(Default)]
struct Description {
    source: Vec<String>,
    reads: BTreeSet<String>,
    actions: BTreeSet<String>,
    notes: Vec<String>,
    owner: Option<String>,
    mode: &'static str,
}

impl Description {
    fn tree(&mut self, node: &Node) {
        self.reads.extend(node.selectors());
        self.actions.extend(node.actions());
    }

    fn panel(&mut self, s: &State, id: &str) {
        if let Some((source,query,node))=s.desktop.panel_declaration(id) {
            self.mode="Panel";
            self.source.push(source.to_owned());
            self.owner=s.desktop.panel_owner(id).map(str::to_owned);
            if !query.is_empty(){self.reads.insert(format!("query {query}"));}
            self.tree(node);
        }
    }

    fn surface(s: &State,spec:&Surface)->Self{
        let mut row=Self::default();
        if let Some(reason) = s.desktop.fallback(spec.id) {
            row.notes.push(reason.to_owned());
        }
        let personal=s.ui.parts.declared.get(spec.id);
        let extension=s.desktop.component(spec.id);
        let provider=personal.or(extension);
        let wraps=components::wraps(s,spec.id);
        let mut native=wraps;
        if let Some(page)=spec.view() {
            if wraps && s.desktop.page_panel(page).is_some(){
                row.panel(s,page);
                native=false;
            }
            if !packages::visible(s,page) {
                if !components::disabled(s,spec.id) {
                    if provider.is_none() && s.desktop.has_view_registration(page){
                        row.notes.push("No enabled provider for this view in the desktop profile.".into());
                    }else{
                        row.notes.push(spec.service().map_or_else(
                            ||"This feature is disabled on the daemon.".into(),
                            |service|format!("The active daemon does not expose {service} for this view.")
                        ));
                    }
                }
                row.mode="Unavailable";
                native=false;
            }else{
                row.actions.insert(canonical(page).to_owned());
            }
        }
        if let Some(component)=provider {
            row.source.insert(0,component.source.clone());
            if personal.is_none() {
                if let Some((id,_))=component.source.split_once(" · ") {
                    row.owner=Some(id.to_owned());
                }
            }else if let Some(lower)=extension {
                row.notes.push(format!("Personal layout takes precedence over {}.",lower.source));
            }
            match &component.content {
                None=>row.mode="Disabled",
                Some(content)=>{
                    if row.mode!="Unavailable" {
                        row.mode=if matches!(content,Node::Widget(Widget::Native)){"Native"}
                            else if wraps{"Wrapped"}else{"Replaced"};
                    }
                    row.tree(content);
                }
            }
        }
        if native {
            if row.mode.is_empty(){row.mode="Native";}
            row.reads.extend(spec.state.split(", ").map(str::to_owned));
            row.actions.extend(spec.actions.split(", ").map(|id|canonical(id).to_owned()));
        }
        if row.source.is_empty(){
            row.source.push(spec.default.to_owned());
        }
        if let Some(error)=row.owner.as_ref().and_then(|owner|s.desktop.installed().find(|p|p.manifest.id==*owner)?.issue) {
            row.notes.push(format!("Showing the last valid release. {error}"));
        }
        row
    }

    fn bindings(&self,s:&State)->Vec<String>{
        let mut keys=Vec::new();
        for b in &s.commands.bindings{
            if self.actions.contains(&b.action) || self.actions.iter().any(|a|
                a.strip_suffix('*').is_some_and(|prefix|b.action.starts_with(prefix))){
                keys.push(format!("{}  ·  {}  ·  {}  ·  {}",b.hint,b.action,b.scope,b.source));
            }
        }
        keys
    }
}

fn describe(s:&State,id:&str,d:Description,q:&str)->Option<El>{
    let t=&s.theme;
    let bindings=d.bindings(s);
    let source=d.source.join("   →   ");
    let join=|set:BTreeSet<String>|set.into_iter().collect::<Vec<_>>().join(", ");
    let reads=join(d.reads);
    let actions=join(d.actions);
    let notes=d.notes.join(" ");
    let summary=format!("{id} · {} · {source} · {reads} · {actions} · {} · {notes}",d.mode,bindings.join(" "));
    if !q.is_empty() && !summary.to_lowercase().contains(q){return None;}
    let mut title=row().w_full().center_y().gap(9.)
        .child(mono(id,14.,t.text).grow(1.))
        .child(label(d.mode,12.,550.,match d.mode{
            "Disabled"|"Unavailable"=>t.waiting,"Native"=>t.muted,_=>t.accent
        }).px(9.).py(4.).radius(8.).fill(c(t.bubble)));
    if let Some(owner)=d.owner {
        title=title.child(pill(t,&format!("component-package-{id}"),"Package",false)
            .on_press(move|s:&mut State,tx:&mut Tx|{
                packages::open(s,"local",tx);
                s.desktop.inspect(&owner);
            }));
    }
    let mut card=group(t).key(format!("component-{id}")).role("group").label(summary)
        .child(title).child(mono(source,12.,t.muted).selectable(true).wrap_anywhere());
    if !notes.is_empty(){card=card.child(label(notes,12.,500.,t.waiting).wrap_anywhere());}
    for (name,values) in [("Reads",reads),("Actions",actions)]{
        if !values.is_empty(){card=card.child(label(format!("{name}  ·  {values}"),12.,450.,t.muted).wrap());}
    }
    if !bindings.is_empty(){
        let mut keys=col().w_full().gap(4.).max_h(104.).scroll(ScrollSpec{stick_bottom:false});
        for key in bindings {keys=keys.child(mono(key,12.,t.accent).selectable(true).wrap_anywhere());}
        card=card.child(keys);
    }
    Some(card)
}

pub(in crate::settings) fn render(s:&State)->El{
    let t=&s.theme;
    let mut list=col().w_full().gap(11.)
        .child(section(t,"Active components","Inspect a provider, its selectors, actions and effective keyboard shortcuts."))
        .child(link(t,"Edit layout","pencil","settings:layout"))
        .child(link(t,"Inspect shortcut","keyboard","config.inspect"))
        .child(filter(s,"Search component, package, field or shortcut"));
    if let Some(error)=&s.diagnostic{
        list=list.child(label(format!("Using the last valid layout. {error}"),13.,500.,t.waiting).wrap_anywhere());
    }
    for id in &s.ui.parts.fallbacks {
        list=list.child(label(format!("{id} is unavailable. Showing its declared fallback."),13.,500.,t.waiting).wrap());
    }
    let q=s.settings.help_query.text.trim().to_lowercase();
    let mut count=0;
    for spec in SURFACES {
        if let Some(card)=describe(s,spec.id,Description::surface(s,spec),&q){
            count+=1;
            list=list.child(card);
        }
    }
    for (id,_,_) in s.desktop.panels(){
        let mut d=Description::default();
        d.panel(s,id);
        if let Some(card)=describe(s,&format!("panel.{id}"),d,&q){
            count+=1;
            list=list.child(card);
        }
    }
    if count==0{list=list.child(label("No matching components.",13.,450.,t.muted));}
    list
}
