//! Rune UI implementation of the Saturn workspace rail. Rune scripts provide the
//! control list, labels, sizes and theme. Session and daemon state stay in State.
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    Appearance, State,
    style::{c, icon, label, rail, spring},
};
use rune_ui::{
    Color, Cx, El, Key, Phase, ScrollPos, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row,
    text_input,
};
use saturn_base::protocol::{
    CiState, ForgeItemKind, ForgeState, Project, ReviewState, Session, SessionKind, SessionStatus,
    SessionView,
};
use serde_json::json;

pub(crate) mod history;
mod layout;
pub(crate) mod keyboard;
mod intent;
pub(crate) use intent::{dismiss as dismiss_hint, preview};
mod drag;
pub(crate) use drag::composer;
pub(crate) use layout::row_settings;
mod menus;
mod model;
mod organize;
mod references;
mod rows;
mod sample;
mod schedule;
mod search;
pub(crate) use search::plain as plain_snippet;

use menus::Menu;
pub(crate) use model::{origin as project_origins,repo_origin};
use model::{Activity, Group, Mode};
pub(crate) use organize::{LastAgent,Preferences, archived,last_agent,observe,on_screen,remember_agent,removed,tick};
pub use sample::{projects, sessions, settled};
pub(crate) use schedule::{modal, modal_open};

const LIST: &str = "rail-threads";
const SEARCH: &str = "rail-search-input";

#[derive(Default)]
pub struct Sidebar {
    cursor: Option<String>,
    visual: bool,
    scroll: ScrollPos,
    searching: bool,
    search:search::Search,
    input: TextEdit,
    host: Option<String>,
    filter: Option<Activity>,
    history: history::History,
    saved: Preferences,
    dirty: bool,
    org: organize::Organization,
    dialog: Option<schedule::Dialog>,
    row_editor: bool,
    intent:intent::Intent,
    menu: Option<(Menu, f32)>,
    archives: HashMap<String, Vec<Session>>,
    sources: HashMap<String, usize>,
    pub(crate) forge: ForgeState,
}

/// Refresh the archive index once per connected machine when its set of active
/// threads changes. The compositing path never sends requests.
pub fn refresh(s: &mut State, _tx: &mut Tx) {
    if !s.sample
        && s.sidebar
            .host
            .as_ref()
            .is_some_and(|name| !s.machines.iter().any(|m| &m.name == name))
    {
        s.sidebar.host = None;
    }
    let sources: HashMap<String, usize> = s
        .machines
        .iter()
        .filter(|m| m.online)
        .map(|m| {
            (
                m.key.clone(),
                s.sessions
                    .iter()
                    .filter(|x| s.machine(&x.id) == m.key)
                    .count(),
            )
        })
        .collect();
    let old = std::mem::replace(&mut s.sidebar.sources, sources.clone());
    if old != sources && s.page == "threads" {
        history::reload(s, _tx);
    }
    s.sidebar
        .archives
        .retain(|machine, _| sources.contains_key(machine));
    for (machine, n) in sources {
        if old.get(&machine) == Some(&n) {
            continue;
        }
        let key = machine.clone();
        s.request(
            &machine,
            "sessions.list",
            json!({"archived":true}),
            move |s, result, _| {
                if s.sidebar.sources.get(&key) == Some(&n)
                    && let Some(rows) = result
                        .ok()
                        .and_then(|v| serde_json::from_value::<Vec<Session>>(v).ok())
                {
                    s.sidebar
                        .archives
                        .insert(key, rows.into_iter().filter(|r| r.archived).collect());
                }
            },
        );
        if machine.is_empty() && !s.sample {
            s.request("", "forge.get", json!({"refresh":false}), |s, reply, _| {
                if let Some(forge) = reply.ok().and_then(|v| serde_json::from_value(v).ok()) {
                    s.sidebar.forge = forge;
                }
            });
        }
    }
}

pub fn visible(s: &State) -> Vec<String> {
    model::groups(s)
        .0
        .iter()
        .filter(|g| {
            !s.sidebar
                .saved
                .folded
                .contains(&organize::section(s, &g.key))
        })
        .flat_map(|g| organize::entries(s, g))
        .filter_map(|entry| match entry {
            organize::Entry::Thread(row) => Some(row.id.clone()),
            _ => None,
        })
        .collect()
}
pub fn jump(s: &mut State, n: &str, tx: &mut Tx) {
    if s.page=="tasks" || modal_open(s) || s.sidebar.menu.is_some(){return;}
    let Some(i)=n.parse::<usize>().ok().and_then(|n|n.checked_sub(1)) else{return;};
    let drafts=if s.sidebar.saved.folded.contains("drafts"){vec![]}else{rows::draft_entries(s)};
    if let Some(draft)=drafts.get(i){
        let key=draft.row.id().to_owned();
        crate::view::drafts::open(s,&key,tx);
    }else if let Some(id)=visible(s).get(i-drafts.len()){
        s.open(id,tx);
    }
}

pub(crate) fn dismiss_selection(s:&mut State)->bool{
    if s.sidebar.menu.is_some(){return false;}
    let had=!s.sidebar.org.selected.is_empty();
    s.sidebar.org.selected.clear();
    s.sidebar.org.anchor=None;
    s.sidebar.visual=false;
    had
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn dot(t: &Appearance, color: u32) -> El {
    let d = t.status_dot;
    el().size(d, d).radius(d / 2.).fill(c(color))
}
fn reset(tx: &mut Tx) {
    tx.scroll_to_instant(LIST, 0., 0.);
}
fn button(key: impl Into<String>, title: impl Into<String>) -> El {
    row()
        .key(key.into())
        .label(title.into())
        .role("button")
        .focusable(true)
        .center_y()
        .radius(8.)
        .hover(Color::WHITE.alpha(0.055))
}
fn tool(
    key: impl Into<String>,
    glyph: &str,
    title: impl Into<String>,
    size: f32,
    color: u32,
) -> El {
    button(key, title)
        .size(22., 22.)
        .center()
        .radius(14.)
        .child(icon(glyph, size, color))
}
fn select(d: El, t: &Appearance, on: bool) -> El {
    if on {
        d.fill(c(t.selected).alpha(0.94))
            .border(1., Color::WHITE.alpha(0.10))
    } else {
        d
    }
}
fn action(d: El, name: impl Into<String>) -> El {
    let name = name.into();
    d.on_press(move |s: &mut State, tx: &mut Tx| s.dispatch(&name, tx))
}

fn header(s: &State, compact: bool, small: bool, counts: [usize; 2]) -> El {
    let t = &s.theme;
    let mut new = button("rail-new", &t.new_thread)
        .h(29.4)
        .px(9.)
        .gap(6.)
        .radius(16.)
        .fill(c(t.selected))
        .border(1., c(t.accent).alpha(0.27))
        .child(icon("compose", 14., t.text));
    if !compact {
        new = new.child(label(&t.new_thread, t.small_font, 600., t.text));
    }
    let top = row()
        .w_full()
        .h(29.4)
        .center_y()
        .px(4.)
        .mb(10.)
        .gap(8.)
        .child(icon("logo", 26., t.accent))
        .child(
            label(&t.brand, 16., 600., t.text)
                .font(TextStyle::new(16., 600.).tracking(-0.35))
                .mb(2.)
                .grow(1.)
                .truncate(),
        )
        .child(action(new, "new_thread"));
    let search = button("rail-search", &t.search)
        .w_full()
        .h(34.)
        .mb(2.)
        .px(9.)
        .gap(9.)
        .fill(c(t.side).alpha(0.62))
        .border(1., Color::WHITE.alpha(0.10))
        .child(icon("search", 14., t.muted))
        .child(
            label(&t.search, t.sidebar_font, 400., t.muted)
                .grow(1.)
                .truncate(),
        )
        .child(
            row()
                .h(19.)
                .center()
                .px(6.)
                .radius(5.)
                .fill(Color::WHITE.alpha(0.035))
                .child(label("Ctrl ⇧ P", 12., 400., t.muted)),
        );
    let mut status = row().w_full().gap(4.).py(5.);
    for (phase, count) in [Activity::Waiting, Activity::Working]
        .into_iter()
        .zip(counts)
    {
        let color = phase.color(t);
        let on = s.sidebar.filter == Some(phase);
        let name = phase.label();
        let glow = dot(t, color)
            .opacity(if phase == Activity::Waiting { 1. } else { 0.45 })
            .child(
                el().pin(Some(-3.), Some(-3.), Some(-3.), Some(-3.))
                    .radius(7.)
                    .fill(c(color).alpha(0.21)),
            );
        status = status.child(
            select(
                button(format!("rail-{name}"), name)
                    .w(0.)
                    .grow(1.)
                    .min_w(0.)
                    .h(29.4)
                    .px(6.)
                    .pb(2.)
                    .gap(6.)
                    .fill(Color::WHITE.alpha(0.035)),
                t,
                on,
            )
            .child(glow)
            .child(
                label(name, t.small_font, 400., if on { t.text } else { t.muted })
                    .grow(1.)
                    .truncate(),
            )
            .child(
                row()
                    .min_w(16.)
                    .h(16.)
                    .center()
                    .radius(8.)
                    .fill(Color::WHITE.alpha(0.086))
                    .child(label(count.to_string(), 11., 700., t.text)),
            )
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.sidebar.filter = (!on).then_some(phase);
                reset(tx);
            }),
        );
    }
    let mut head = col()
        .w_full()
        .gap(2.)
        .child(top)
        .child(action(search, "search"))
        .child(status);
    let reviews = model::review_count(s);
    let panels = s
        .desktop
        .panels()
        .map(|(id, name, glyph)| (glyph.to_owned(), name.to_owned(), format!("panel:{id}")))
        .collect::<Vec<_>>();
    for (i, (glyph, name, command)) in s.nav.iter().chain(&panels).enumerate() {
        if !crate::settings::packages::visible(s, command) {
            continue;
        }
        let on = s.page == *command;
        let (name,glyph) = s.desktop.page_panel(command).unwrap_or((name,glyph));
        let mut link = select(
            button(format!("rail-link-{i}"), name)
                .w_full()
                .h(if small { 28. } else { 34. })
                .px(10.)
                .pb(2.)
                .gap(10.),
            t,
            on,
        )
        .child(icon(glyph, 16., if on { t.accent } else { t.muted }))
        .child(
            label(name, t.sidebar_font, if on { 600. } else { 400. }, t.text)
                .grow(1.)
                .truncate(),
        );
        if command == "review" && reviews != 0 {
            link = link.child(label(reviews.to_string(), 11., 400., t.muted).mr(5.));
        }
        head = head.child(action(link, command));
    }
    crate::pages::pinned_bots(s,head,small)
}

fn close_search(s: &mut State, tx: &mut Tx) {
    s.sidebar.input.clear();
    s.sidebar.searching = false;
    reset(tx);
}

fn project_bar(s: &State, y: f32, small: bool) -> El {
    let t = &s.theme;
    let ui = &s.sidebar;
    let title = if model::mode(s) == Mode::Projects {
        t.projects.as_str()
    } else {
        "Threads"
    };
    let mut controls = row()
        .w_full()
        .center_y()
        .h(22.)
        .pl(8.)
        .pr(2.)
        .mt(if small { 9. } else { 16. })
        .mb(6.)
        .child(
            label(title, t.small_font, 500., t.dim)
                .mb(1.)
                .grow(1.)
                .truncate(),
        )
        .on_secondary_press(|s: &mut State, p, tx| menus::show(s, Menu::Display, p.y, tx));
    if s.sample || s.machines.len() > 1 {
        controls = controls.child(
            select(
                tool("rail-host", "globe", "Filter environments", 14., t.muted),
                t,
                ui.host.is_some(),
            )
            .on_press(move |s: &mut State, tx: &mut Tx| menus::show(s, Menu::Hosts, y, tx)),
        );
    }
    controls = controls
        .child(
            select(
                tool("rail-find", "search", "Search sessions", 14., t.muted),
                t,
                ui.searching,
            )
            .on_press(|s: &mut State, tx: &mut Tx| {
                if s.sidebar.searching {
                    close_search(s, tx);
                } else {
                    s.sidebar.searching = true;
                    tx.focus(SEARCH, false);
                }
            }),
        )
        .child(
            tool("rail-sort", "sort", "Sort sessions", 14., t.muted)
                .on_press(move |s: &mut State, tx: &mut Tx| menus::show(s, Menu::Sort, y, tx)),
        )
        .child(
            select(
                tool("rail-status", "updown", "Sort by status", 14., t.muted),
                t,
                model::mode(s) == Mode::Status,
            )
            .on_press(|s: &mut State, tx: &mut Tx| {
                s.sidebar.dirty = true;
                s.sidebar.saved.mode = if model::mode(s) == Mode::Status {
                    Mode::Projects
                } else {
                    Mode::Status
                };
                s.sidebar.saved.mode_set=true;
                reset(tx);
            }),
        )
        .child(
            tool("rail-display", "more", "Project display", 16., t.muted)
                .on_press(move |s: &mut State, tx: &mut Tx| menus::show(s, Menu::Display, y, tx)),
        );
    let mut bar = col().w_full().gap(2.).child(controls);
    if let Some(machine) = &ui.host {
        bar = bar.child(
            button("rail-clear-host", "Clear environment filter")
                .px(8.)
                .h(26.)
                .gap(6.)
                .child(icon("globe", 13., t.muted))
                .child(label(machine, 12., 400., t.text).grow(1.).truncate())
                .child(icon("x", 12., t.muted))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.sidebar.host = None;
                    reset(tx);
                }),
        );
    }
    if ui.searching {
        bar = bar.child(
            text_input(&ui.input, TextStyle::new(13., 400.))
                .key(SEARCH)
                .label("Filter sessions")
                .single_line()
                .h(32.)
                .w_full()
                .px(8.)
                .radius(7.)
                .fill(c(t.background))
                .border(1., c(t.accent).alpha(0.65))
                .color(c(t.text))
                .placeholder("Search sessions, branches…", c(t.dim))
                .on_edit(|s: &mut State| &mut s.sidebar.input)
                .on_input_change(|_: &mut State, tx| reset(tx))
                .on_input_key(|s: &mut State, event, tx| {
                    if event.key == Key::Escape {
                        close_search(s, tx);
                        true
                    } else {
                        false
                    }
                })
                .on_submit(|s: &mut State, tx: &mut Tx| {
                    if let Some(id) = model::groups(s)
                        .0
                        .iter()
                        .find_map(|g| g.sessions.first())
                        .map(|r| r.id.clone())
                    {
                        close_search(s, tx);
                        s.open(&id, tx);
                    }
                }),
        );
    }
    if let Some(filter) = ui.filter {
        bar = bar.child(
            row()
                .h(26.)
                .center_y()
                .px(8.)
                .child(label(filter.label(), 12., 400., t.text))
                .child(spring())
                .child(
                    button("rail-clear-status", "Clear filter")
                        .child(label("Clear filter", 12., 400., t.working))
                        .on_press(|s: &mut State, tx: &mut Tx| {
                            s.sidebar.filter = None;
                            reset(tx);
                        }),
                ),
        );
    }
    bar
}

fn footer(s: &State) -> El {
    let t = &s.theme;
    let machine = |online| {
        row()
            .size(20., 20.)
            .center()
            .child(icon("laptop", 16., t.text))
            .child(dot(t, if online { t.idle } else { t.offline }).pin(
                None,
                None,
                Some(-2.),
                Some(-1.),
            ))
    };
    let local = s.machines.iter().find(|m| m.key.is_empty());
    let name = local.map_or("saturnd", |m| m.name.as_str());
    let mut hosts = button("rail-machines", "Machines")
        .grow(1.)
        .shrink()
        .min_w(0.)
        .clip_x()
        .h(30.)
        .gap(8.)
        .px(8.)
        .child(machine(local.is_some_and(|m| m.online)))
        .child(row().shrink().min_w(0.).clip_x().grow(1.).child(label(
            name,
            t.sidebar_font,
            400.,
            t.text,
        )));
    if s.sample {
        hosts = hosts
            .child(label("47%", 11., 400., t.muted))
            .children(sample::HOSTS.iter().skip(1).map(|_| machine(true)));
    } else {
        hosts = hosts.children(
            s.machines
                .iter()
                .filter(|m| !m.key.is_empty())
                .map(|m| machine(m.online)),
        );
    }
    let mut line = row()
        .w_full()
        .gap(4.)
        .center_y()
        .h(30.)
        .child(action(
            tool(
                "rail-terminals",
                "terminal",
                "Running terminals",
                15.,
                t.muted,
            ),
            "terminals",
        ))
        .child(action(hosts, "machines"));
    for (name, glyph, title) in [
        ("updates", "update", "Updates"),
        ("usage", "usage", "Usage"),
        ("settings", "gear", "Settings"),
    ] {
        let mut control = select(
            tool(format!("rail-{name}"), glyph, title, 16., t.muted).size(28., 28.),
            t,
            s.page == name,
        );
        if s.sample && name == "updates" {
            control = control.child(dot(t, t.working).pin(None, Some(4.), Some(4.), None));
        }
        line = line.child(action(control, name));
    }
    col()
        .w_full()
        .mt(4.)
        .gap(8.)
        .child(el().h(1.).w_full().fill(c(t.divider)))
        .child(line)
}

fn projects_view(s: &State, groups: &[Group<'_>]) -> El {
    let t = &s.theme;
    let mut list = col()
        .key(LIST)
        .w_full()
        .grow(1.)
        .min_h(0.)
        .shrink()
        .gap(6.)
        .pr(t.sidebar_padding)
        .scroll(ScrollSpec::default())
        .on_scroll_offset_state(|s:&mut State,p,_|{s.sidebar.scroll=p;intent::dismiss(s);});
    if let Some(prompts)=rows::drafts(s){list=list.child(prompts);}
    if groups.is_empty() {
        list = list.child(label("No matching sessions", 12., 400., t.muted).ml(8.));
    }
    let mut children = HashMap::new();
    for session in &s.sessions {
        if let Some(parent) = &session.parent_id
            && session.status != SessionStatus::Exited
        {
            *children.entry(parent.as_str()).or_default() += 1;
        }
    }
    for g in groups {
        list = list.child(rows::group(s, g, &children));
    }
    let mut view = col().grow(1.).min_h(0.).shrink().child(list);
    let pos = &s.sidebar.scroll;
    let (h, max) = (pos.viewport[1], pos.max[1]);
    if h > 0. && max > 0. {
        let thumb = (h * h / (h + max)).clamp(20_f32.min(h), h);
        let travel = (h - thumb).max(1.);
        let y = travel * (pos.offset[1] / max).clamp(0., 1.);
        view = view.child(
            el().key("rail-thumb")
                .pin(None, Some(y), Some(-6.), None)
                .size(6., thumb)
                .radius(3.)
                .fill(Color::WHITE.alpha(0.09))
                .hover(Color::WHITE.alpha(0.22))
                .on_drag(move |_: &mut State, drag, tx| {
                    if matches!(drag.phase, Phase::Down) {
                        drag.data = y;
                    }
                    tx.scroll_to_instant(
                        LIST,
                        0.,
                        (drag.data + drag.dy).clamp(0., travel) / travel * max,
                    );
                }),
        );
    }
    view
}

pub fn render(s: &State, cx: &mut Cx<State>) -> El {
    let t = &s.theme;
    if s.page == "tasks" && crate::pages::enabled(s) && crate::settings::packages::native(s,"tasks") {
        return rail(t)
            .key("workspace-task-sidebar")
            .role("navigation")
            .label("Tasks")
            .w_full()
            .h_full()
            .min_w(0.)
            .min_h(0.)
            .pb(8.)
            .pr(4.)
            .child(crate::pages::task_nav(s))
            .child(footer(s).ml(2.).pr(6.))
            .child(
                el().w(1.)
                    .pin(None, Some(0.), Some(0.), Some(0.))
                    .fill(c(t.divider)),
            );
    }
    let (groups, counts) = model::groups(s);
    let bounds =
        cx.window_layout("workspace-sidebar")
            .unwrap_or([0., 0., 270., cx.window_height()]);
    let small = bounds[3] <= 740.;
    let y = cx
        .window_layout("rail-display")
        .map_or(352., |rect| rect[1] + rect[3] + 3.);
    let mut pane = rail(t)
        .key("workspace-sidebar")
        .role("navigation")
        .label("Projects and threads")
        .w_full()
        .h_full()
        .min_w(0.)
        .min_h(0.)
        .pt(12.)
        .pb(8.)
        .pl(2.)
        .pr(t.sidebar_padding + 1.)
        .gap(2.)
        .child(crate::view::components::decorate(
            s,
            "navigation",
            header(s, bounds[2] < 248., small, counts),
        ))
        .child(project_bar(s, y, small))
        .children(organize::bar(s, y))
        .child(projects_view(s, &groups))
        .child(footer(s))
        .child(
            el().w(1.)
                .pin(None, Some(0.), Some(0.), Some(0.))
                .fill(c(t.divider)),
        );
    if let Some((menu, y)) = &s.sidebar.menu {
        pane = pane.child(menus::render(s, menu, *y - bounds[1], bounds[3]));
    }
    pane
}

pub(crate) fn use_order(s:&mut State){
    let ui=&mut s.sidebar;
    ui.saved.mode_set=false;
    ui.saved.mode=Mode::Projects;
    ui.dirty=true;
}

pub(crate) fn attention(s:&State,row:&Session)->(bool,bool){
    let waiting=s.waiting.contains(&row.id) || s.sidebar.org.questions.contains(&row.id) ||
        crate::settings::packages::mcp::waiting(s,&row.id)>0;
    (waiting,row.status==SessionStatus::Running || s.sidebar.org.busy.contains(&row.id))
}
