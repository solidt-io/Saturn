//! Native pages for the actions contributed by ui::nav. Data is fetched on
//! navigation and daemon events, never as a side effect of rendering a frame.
use crate::{
    Appearance, State,
    style::{c, icon, label, mono, spring, surface},
};
use anyhow::{Result, bail, ensure};
use rune_ui::{Color, Cx, El, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row, text_input};
use saturn_base::protocol::{BoardStatus, BoardTask, ForgeState, Session};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

mod board;
pub(crate) use board::keyboard::{find_in, open_result, select_project};
pub(crate) fn native_tasks(s: &State) -> bool {
    available(s,"tasks") && crate::settings::packages::native(s,"tasks") && s.desktop.page_panel("tasks").is_none()
}
pub(crate) use board::keyboard::{active as board_keys, cancel_range, command as task_command, editing as typing_task};
pub(crate) use board::{thread_tasks,open_task};
mod controls;
use controls::*;
mod bots;
pub(crate) use bots::{Pin as BotPin, header as pinned_bots};
mod models;
mod demo;
mod docs;
mod review;
pub(crate) use review::{command as review_command,review_available};
mod spaces;
pub(crate) use spaces::{load_spaces, space_settings};
pub(crate) use docs::open_link;
#[cfg(test)]
mod tests;
mod wiki;
pub(crate) use wiki::{load_settings as load_wiki, settings_form as wiki_settings};

#[derive(Default)]
pub struct Pages {
    board: board::Board,
    docs: docs::Docs,
    spaces: spaces::Spaces,
    bots: bots::Bots,
    review: review::Review,
    wiki: wiki::Wiki,
    demo: Option<demo::Demo>,
    // Switching between a page provider and the original view remounts
    // the original subscriptions once. A layout edit alone need not refetch.
    native_page: Option<String>,
    // Drop stale read replies (e.g. selecting a second file before the first
    // arrives). A second click cannot enqueue the same write twice.
    requests: HashMap<(&'static str, bool), u64>,
    next: u64,
}

// Finder reads have their own lifetime and must not supersede a board
// refresh, a document draft, or another pending page request.
pub(crate) fn find_data(s:&mut State,method:&'static str,params:Value,tx:&mut Tx,
    done:impl FnOnce(&mut State,crate::client::Reply)+'static) {
    if s.sample {
        let reply=demo::respond(s,method,&params).map_err(|e|e.to_string());
        done(s,reply);
    }else{
        s.request("",method,params,move|s,reply,_|{
            if native_tasks(s) {done(s,reply);}
            else {done(s,Err("Tasks is no longer active".into()));}
        });
        tx.request_poll();
    }
}

pub fn enabled(s:&State)->bool{ available(s,&s.page) }

pub fn available(s:&State,page:&str)->bool{
    saturn_rune::ui::view_surface(page).is_some_and(|spec|spec.page()) && crate::settings::packages::visible(s,page)
        && (page=="design" || s.desktop.page_panel(page).is_some() || s.nav.iter().chain(&s.tools).any(|(_,_,action)|saturn_rune::commands::target(action)==page)
            || s.commands.bindings.iter().any(|b|b.source!="Standard" && saturn_rune::commands::target(&b.action)==page)
            || s.root.has_action(saturn_rune::ui::Action::Workspace(page.to_owned()))
            || s.root.has_action(saturn_rune::ui::Action::Workspace(saturn_rune::commands::canonical(page).to_owned())))
}

/// Deep links that already prepared a native subview must not load the
/// default index again on the next frame.
fn enter_native(s:&mut State, page:&str)->bool{
    if !available(s,page) || !crate::settings::packages::native(s,page){return false;}
    s.page=page.to_owned();
    s.pages.native_page=Some(s.page.clone());
    true
}

pub fn open(s: &mut State, tx: &mut Tx) {
    if !enabled(s) || !crate::settings::packages::native(s,&s.page) {
        s.pages.native_page=None;
        return;
    }
    s.pages.native_page=Some(s.page.clone());
    match s.page.as_str() {
        "design" => crate::design::open(s,tx),
        "tasks" => board::open(s, tx),
        "bots" => bots::open(s, tx),
        "review" => review::load(s, false, tx),
        "wiki" | "skills" => wiki::open(s, tx),
        _ => {}
    }
}

pub fn event(s: &mut State, machine: &str, name: &str, data: &Value, tx: &mut Tx) {
    bots::event(s,machine,name);
    if !machine.is_empty() {
        return;
    }
    if name=="wiki.changed" && s.page=="settings" && s.settings.tab=="wiki" && crate::settings::packages::native(s,"wiki"){
        wiki::status(s,data.clone(),tx);
    }
    if name == "session.removed" && let Some(id)=data["id"].as_str(){
        review::remove(s,id);
    }
    if name=="board.changed" {s.pages.board.invalidate_links();}
    if name == "forge.changed" {
        if let Ok(state) = serde_json::from_value(data.clone()) {
            review::set(s, state);
        }
    } else if enabled(s) && crate::settings::packages::native(s,&s.page) {
        match (s.page.as_str(), name) {
            ("tasks", "board.changed") => board::load(s, tx),
            ("wiki" | "skills", "wiki.changed") => wiki::status(s, data.clone(), tx),
            ("wiki" | "skills", "wiki.pages") => wiki::list(s, tx),
            _ => {}
        }
    }
}

pub fn render(s: &State, cx: &mut Cx<State>) -> El {
    let narrow = cx
        .window_layout("workspace-page")
        .map_or(cx.window_width() - 270., |r| r[2])
        < 720.;
    let Some(spec)=saturn_rune::ui::view_surface(&s.page) else{return back(s);};
    let native=if !crate::view::components::wraps(s,spec.id) {
        el()
    }else if s.desktop.page_panel(&s.page).is_some(){
        crate::view::components::decorate(s,"panel",crate::desktop::render(s,&s.page))
    }else{match s.page.as_str() {
        "design" => crate::design::render(s,cx),
        "tasks" => board::render(s, narrow),
        "bots" => bots::render(s, narrow),
        "review" => review::render(s, narrow),
        "wiki" | "skills" => wiki::render(s, narrow),
        _ => back(s),
    }};
    let content=crate::view::components::decorate(s,spec.id,native);
    surface(&s.theme)
        .key(format!("page-{}", s.page))
        .w_full()
        .h_full()
        .min_w(0.)
        .min_h(0.)
        .child(content)
}

pub(crate) fn documents_open(s:&State) -> bool {
    s.page=="tasks" && docs::active(s) && native_tasks(s)
}
pub(crate) fn doc_command(s:&mut State,action:&str,tx:&mut Tx) {
    if documents_open(s) {docs::command(s,action,tx);}
    else {s.notice=Some("Open a document library first.".into());}
}

pub(crate) fn shared_issues(s:&State) -> bool {
    s.page=="tasks" && s.pages.spaces.shared() && !s.pages.spaces.docs() && native_tasks(s)
}

pub fn key(s: &mut State, event: &rune_ui::KeyEvent, tx: &mut Tx) -> bool {
    if s.page != "tasks" || !enabled(s) || !crate::settings::packages::native(s,"tasks") { return false; }
    if docs::active(s) {
        return docs::key(s, event, tx, s.commands.normal_keys);
    }
    spaces::key(s, event, tx)
}

pub fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    bots::tick(s,now,tx);
    if !saturn_rune::ui::view_surface(&s.page).is_some_and(|spec|spec.page()) {
        s.pages.native_page=None;
        return false;
    }
    if !enabled(s) {
        s.pages.native_page=None;
        s.page.clear();
        return true;
    }
    if !crate::settings::packages::native(s,&s.page) {
        s.pages.native_page=None;
        return false;
    }
    if s.pages.native_page.as_ref()!=Some(&s.page) {
        open(s,tx);
        return true;
    }
    s.page == "tasks" && (docs::tick(s, now, tx) || spaces::tick(s, now, tx))
}

pub fn task_nav(s: &State) -> El {
    board::nav(s)
}

fn call(
    s: &mut State,
    machine: &str,
    method: &'static str,
    params: Value,
    tx: &mut Tx,
    done: impl FnOnce(&mut State, Value, &mut Tx) -> Result<()> + 'static,
) {
    let read = matches!(
        method,
        "board.list"
            | "board.history"
            | "forge.reviewerCandidates"
            | "bots.list"
            | "wiki.pages"
            | "wiki.guide"
            | "wiki.status"
            | "wiki.read"
            | "forge.get"
            | "forge.detail"
            | "forge.patch"
    ) || method == "board.docs"
        && matches!(params["request"]["action"].as_str(), Some("read" | "list"));
    let key = (method, read);
    if !read && s.pages.requests.contains_key(&key) {
        return;
    }
    s.pages.next += 1;
    let id = s.pages.next;
    s.pages.requests.insert(key, id);
    let finish = move |s: &mut State, result: Result<Value, String>, tx: &mut Tx| {
        if s.pages.requests.get(&key) != Some(&id) {
            return;
        }
        s.pages.requests.remove(&key);
        let result = result
            .map_err(anyhow::Error::msg)
            .and_then(|v| done(s, v, tx));
        if let Err(e) = result {
            s.error = Some(format!("{method} · {e}"));
        }
    };
    if s.sample {
        let reply = demo::respond(s, method, &params).map_err(|e| e.to_string());
        finish(s, reply, tx);
    } else {
        s.request(machine, method, params, finish);
    }
}

fn open_session(s: &mut State, machine: &str, value: Value, tx: &mut Tx) -> Result<()> {
    let session: Session = serde_json::from_value(value)?;
    let id = session.id.clone();
    s.put_session(machine, session);
    s.open(&id, tx);
    Ok(())
}

fn title(s: &State) -> El {
    let t = &s.theme;
    let (glyph, name) = s
        .nav
        .iter()
        .find(|(_, _, a)| *a == s.page)
        .map(|(i, n, _)| (i.as_str(), n.as_str()))
        .unwrap_or(("board", "Tasks"));
    line()
        .h(t.titlebar_height)
        .w_full()
        .px(14.)
        .child(back(s))
        .child(icon(glyph, 17., t.accent))
        .child(label(name, 15., 600., t.text).truncate())
        .child(spring())
}
fn back(s: &State) -> El {
    tool(&s.theme, "page-back", "back", "Threads")
        .on_press(|s: &mut State, tx: &mut Tx| s.dispatch("chat", tx))
}
fn local_projects(s: &State) -> impl Iterator<Item = &saturn_base::protocol::Project> {
    s.projects.iter().filter(|p| {
        s.machine(&p.id).is_empty()
            && p.id != "wiki"
            && !(s.sample && matches!(p.id.as_str(), "saturn-odin" | "saturn-freja"))
    })
}
fn project_name<'a>(s: &'a State, id: &'a str) -> &'a str {
    if id.is_empty() {
        "All projects"
    } else {
        s.projects
            .iter()
            .find(|p| p.id == id)
            .map_or(id, |p| &p.name)
    }
}
fn current_project(s: &State) -> Option<String> {
    let selected = s.active().map(|a| a.project_id.as_str()).or(s.ui.project.as_deref());
    // An explicitly selected project owns the default for a new task. A
    // remote project must never silently write to the first local repo.
    local_projects(s)
        .find(|p| selected.is_none_or(|id| id == p.id))
        .map(|p| p.id.clone())
}
