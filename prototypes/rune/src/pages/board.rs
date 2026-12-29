use super::*;
use BoardStatus::*;
pub(crate) mod keyboard;

#[derive(Default)]
pub(super) struct Board {
    tasks: Vec<BoardTask>,
    selection: crate::commands::Selection,
    focus_on_load: bool,
    inspect_on_load: Option<(String, String)>,
    links: HashMap<String,Vec<usize>>,
    revision:u64,
    indexed:bool,
    scope: Option<String>,
    filter: TextEdit,
    section: Section,
    facet: Option<(bool, String)>,
    choose_project: bool,
    list: bool,
    all: bool,
    sort: usize,
    priority: String,
    edit: Edit,
    edit_generation: u64,
    pinned: Vec<String>,
}

#[derive(Default, Copy, Clone, PartialEq, Eq)]
enum Section {
    Overview,
    #[default]
    Work,
    Docs,
    Areas,
    Labels,
    Inbox,
}
use Section::*;
const SECTIONS: [(Section, &str, &str); 6] = [
    (Overview, "overview", "Overview"),
    (Work, "lanes", "Work items"),
    (Docs, "wiki", "Docs"),
    (Areas, "cube", "Areas"),
    (Labels, "tag", "Labels"),
    (Inbox, "archive", "Inbox"),
];

fn name(c: BoardStatus) -> &'static str {
    match c {
        Backlog => "Backlog",
        Ready => "Ready",
        Doing => "Doing",
        Blocked => "Blocked",
        Review => "Review",
        Ci => "CI",
        Mergeable => "Mergeable",
        Done => "Done",
    }
}
fn color(t: &Appearance, c: BoardStatus) -> u32 {
    match c {
        Backlog => t.dim,
        Ready => t.accent,
        Doing => t.working,
        Blocked => t.error,
        Review | Ci => t.waiting,
        Mergeable | Done => t.idle,
    }
}
fn needs_review(item: &BoardTask) -> bool {
    item.status == Review || item.subtasks.iter().any(|sub| sub.review)
}
const PRIORITIES: [&str; 5] = ["", "urgent", "high", "medium", "low"];
const SORTS: [&str; 4] = ["Recently updated", "Title", "Priority", "Due date"];

pub(super) fn open(s: &mut State, tx: &mut Tx) {
    if s.pages.board.scope.is_none() {
        s.pages.board.scope = Some(current_project(s).unwrap_or_default());
    }
    spaces::open(s, tx);
    s.pages.board.focus_on_load = keyboard::active(s);
    // Put focus inside the board before Rune retires the previous pane.
    // Otherwise an unrelated notification can acquire it and look like
    // deliberate navigation when the asynchronous list arrives.
    if s.pages.board.focus_on_load {
        keyboard::focus(s, s.pages.board.selection.cursor.clone(), tx);
    }
    load(s, tx);
    if !s.pages.spaces.shared() && s.pages.board.section == Docs {
        docs::load(s, tx);
    }
}

pub(super) fn load(s: &mut State, tx: &mut Tx) {
    let revision=s.pages.board.revision;
    call(s, "", "board.list", json!({}), tx, move|s, v, tx| {
        if revision!=s.pages.board.revision{return Ok(());}
        let focused=keyboard::focused_card(s,tx);
        s.pages.board.tasks = serde_json::from_value(v)?;
        if let Some(id)=focused {
            keyboard::focus(s,Some(id),tx);
        }
        s.pages.board.index_links();
        keyboard::loaded(s,tx);
        form::refresh_history(s,tx);
        Ok(())
    });
}

fn navigate(s: &mut State, section: Section, tx: &mut Tx) {
    s.pages.spaces.leave_view();
    let b = &mut s.pages.board;
    b.selection.cancel();
    b.section = section;
    b.facet = None;
    b.choose_project = false;
    b.filter.clear();
    b.priority.clear();
    if section == Docs {
        docs::enter(s, None, tx);
    }
}

pub(super) fn return_from_docs(s: &mut State, task: Option<String>, tx: &mut Tx) {
    navigate(s, Work, tx);
    if let Some(task) = task
        && s.pages.board.scoped().any(|item| item.ref_ == task)
    {
        inspect(s, &task, tx);
    }
}

// The rail only observes an already loaded local board. A hidden change
// invalidates the index without requesting task data in the background.
pub(crate) fn thread_tasks<'a>(s:&'a State,session:&Session)->Vec<&'a BoardTask>{
    let board=&s.pages.board;
    let Some(rows)=board.links.get(&session.id) else{return vec![];};
    if !s.machine(&session.id).is_empty() || !available(s,"tasks") || !crate::settings::packages::native(s,"tasks"){return vec![];}
    rows.iter().filter_map(|&i|board.tasks.get(i)).filter(|task|task.project_id==session.project_id).collect()
}

pub(crate) fn open_task(s:&mut State,session:&str,id:&str,tx:&mut Tx){
    let Some(row)=s.sessions.iter().find(|r| r.id==session) else{return;};
    if !thread_tasks(s,row).iter().any(|task|task.ref_==id){return;}
    s.pages.board.scope=Some(row.project_id.clone());
    navigate(s,Work,tx);
    s.dispatch("tasks",tx);
    if s.page=="tasks"{inspect(s,id,tx);}
}

impl Board {
    pub(super) fn invalidate_links(&mut self){
        self.indexed=false;
        self.links.clear();
        self.revision=self.revision.wrapping_add(1);
    }

    fn index_links(&mut self){
        self.links.clear();
        for (index,task) in self.tasks.iter().enumerate(){
            for session in task.subtasks.iter().filter_map(|sub|sub.session_id.as_ref()){
                let list=self.links.entry(session.clone()).or_default();
                if list.last()!=Some(&index){list.push(index);}
            }
        }
        self.indexed=true;
    }

    pub(super) fn docs(&self) -> bool {
        self.section == Docs
    }
    pub(super) fn task_names(&self) -> Vec<(String, String)> {
        self.scoped()
            .map(|item| (item.ref_.clone(), format!("{} · {}", item.ref_, item.title)))
            .collect()
    }
    pub(super) fn scope(&self) -> &str {
        self.scope.as_deref().unwrap_or_default()
    }
    fn scoped(&self) -> impl Iterator<Item = &BoardTask> + Clone {
        self.tasks
            .iter()
            .filter(|x| self.scope().is_empty() || x.project_id == self.scope())
    }
    fn groups(&self, labels: bool) -> BTreeMap<&str, Vec<&BoardTask>> {
        let mut map: BTreeMap<&str, Vec<&BoardTask>> = BTreeMap::new();
        for row in self.scoped() {
            let names = if labels {
                row.labels.as_slice()
            } else {
                row.module.as_slice()
            };
            for name in names.iter().filter(|n| !n.is_empty()) {
                map.entry(name).or_default().push(row);
            }
        }
        map
    }
    pub(super) fn rows<'a>(&'a self, s: &'a State) -> Vec<&'a BoardTask> {
        let query = self.filter.text.trim().to_lowercase();
        let mut rows: Vec<_> = self
            .scoped()
            .filter(|x| {
                if self.section == Inbox && !needs_review(x) {
                    return false;
                }
                if !self.priority.is_empty() && x.priority.as_deref() != Some(&self.priority) {
                    return false;
                }
                if let Some((labels, value)) = &self.facet
                    && !(if *labels {
                        x.labels.contains(value)
                    } else {
                        x.module.as_ref() == Some(value)
                    })
                {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                let text = [
                    x.ref_.as_str(),
                    x.title.as_str(),
                    &x.body,
                    x.module.as_deref().unwrap_or_default(),
                    x.priority.as_deref().unwrap_or_default(),
                    x.due.as_deref().unwrap_or_default(),
                    &x.labels.join(" "),
                    name(x.column),
                    project_name(s, &x.project_id),
                ]
                .join(" ")
                .to_lowercase();
                query.split_whitespace().all(|word| text.contains(word))
            })
            .collect();
        let rank = |x: &&BoardTask| {
            PRIORITIES
                .iter()
                .skip(1)
                .position(|p| x.priority.as_deref() == Some(*p))
                .unwrap_or(4)
        };
        rows.sort_by(|a, b| {
            match self.sort {
                1 => a.title.cmp(&b.title),
                2 => rank(a).cmp(&rank(b)),
                3 => a
                    .due
                    .as_deref()
                    .unwrap_or("9999")
                    .cmp(b.due.as_deref().unwrap_or("9999")),
                _ => std::cmp::Ordering::Equal,
            }
            .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        rows
    }
}

fn link(
    t: &Appearance,
    key: impl Into<String>,
    glyph: &str,
    name: &str,
    on: bool,
    count: Option<usize>,
) -> El {
    let mut button = btn(t, key, name)
        .w_full()
        .h(34.)
        .radius(8.)
        .gap(10.)
        .child(icon(glyph, 16., if on { t.accent } else { t.muted }))
        .child(
            label(name, t.sidebar_font, if on { 500. } else { 400. }, t.text)
                .grow(1.)
                .truncate(),
        );
    if on {
        button = button.fill(c(t.selected)).border(1., c(t.border));
    }
    if let Some(n) = count {
        button = button.child(label(n.to_string(), 11., 400., t.muted));
    }
    button
}
fn search(s: &State) -> El {
    let b = &s.pages.board;
    let t = &s.theme;
    let mut field = line()
        .w_full()
        .px(9.)
        .radius(8.)
        .border(1., c(t.border))
        .fill(c(t.side).alpha(0.7))
        .child(icon("search", 14., t.muted))
        .child(flex(
            input(t, "tasks-search", "Search work items", &b.filter, |s| {
                &mut s.pages.board.filter
            })
            .px(0.)
            .fill(Color::TRANSPARENT)
            .border(0., Color::TRANSPARENT)
            .on_submit(keyboard::filtered)
            .on_key_preview(keyboard::filter_key)
            .on_input_change(|s: &mut State, _| {
                s.pages.board.selection.cancel();
                s.pages.spaces.leave_view();
                let b = &mut s.pages.board;
                if !matches!(b.section, Work | Inbox) {
                    b.section = Work;
                    b.facet = None;
                }
            }),
        ));
    if !b.filter.text.is_empty() {
        field = field.child(
            tool(t, "tasks-clear", "x", "Clear search")
                .on_press(|s: &mut State| s.pages.board.filter.clear()),
        );
    }
    field
}
pub(super) fn nav(s: &State) -> El {
    let t = &s.theme;
    let b = &s.pages.board;
    let mut content = scroll("tasks-nav")
        .gap(2.)
        .px(8.)
        .pt(8.)
        .child(
            link(t, "tasks-back", "back", "Threads", false, None)
                .mb(8.)
                .on_press(|s: &mut State, tx: &mut Tx| s.dispatch("chat", tx)),
        )
        .child(
            link(
                t,
                "tasks-project",
                "folder",
                project_name(s, b.scope()),
                b.choose_project,
                None,
            )
            .child(icon("chev-d", 13., t.dim))
            .on_press(|s: &mut State| s.pages.board.choose_project ^= true),
        );
    if b.choose_project {
        for id in std::iter::once("").chain(local_projects(s).map(|p| p.id.as_str())) {
            let key = id.to_owned();
            content = content.child(
                link(
                    t,
                    format!("tasks-scope-{id}"),
                    "folder",
                    project_name(s, id),
                    b.scope() == id,
                    None,
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.pages.board.scope = Some(key.clone());
                    navigate(s, Work, tx);
                }),
            );
        }
    }
    content = content.child(search(s).mt(8.).mb(8.));
    for (section, glyph, title) in SECTIONS {
        let count = match section {
            Work => Some(b.scoped().count()),
            Inbox => Some(b.scoped().filter(|t| needs_review(t)).count()),
            _ => None,
        };
        content = content.child(
            link(
                t,
                format!("tasks-nav-{glyph}"),
                glyph,
                title,
                !s.pages.spaces.shared() && b.section == section && b.facet.is_none(),
                count,
            )
            .on_press(move |s: &mut State, tx: &mut Tx| navigate(s, section, tx)),
        );
    }
    content = content.child(
        link(
            t,
            "tasks-shared",
            "globe",
            if s.pages.spaces.available() {
                "Shared tasks"
            } else {
                "Set up shared tasks"
            },
            s.pages.spaces.shared(),
            None,
        )
        .on_press(spaces::show),
    );
    for labels in [false, true] {
        let groups = b.groups(labels);
        if groups.is_empty() {
            continue;
        }
        content = content.child(
            hint(t, if labels { "Labels" } else { "Areas" })
                .ml(10.)
                .mt(14.)
                .mb(6.),
        );
        for (name, items) in groups {
            let facet = (labels, name.to_owned());
            content = content.child(
                link(
                    t,
                    format!("tasks-facet-{labels}-{name}"),
                    if labels { "tag" } else { "cube" },
                    name,
                    !s.pages.spaces.shared() && b.facet.as_ref() == Some(&facet),
                    Some(items.len()),
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    navigate(s, Work, tx);
                    s.pages.board.facet = Some(facet.clone());
                }),
            );
        }
    }
    for task in b.scoped().filter(|t| b.pinned.contains(&t.ref_)) {
        let id = task.ref_.clone();
        content = content.child(
            link(
                t,
                format!("tasks-pinned-{id}"),
                "pin",
                &task.title,
                false,
                None,
            )
            .on_press(move |s: &mut State, tx: &mut Tx| {
                navigate(s, Work, tx);
                inspect(s, &id, tx)
            }),
        );
    }
    content
}
mod form;
use form::{Edit, create, inspect};

#[derive(Clone)]
struct CardDrag(String);
fn stage(t: &Appearance, status: BoardStatus) -> El {
    let color = color(t, status);
    let dot = el()
        .size(13., 13.)
        .radius(7.)
        .center()
        .border(1.5, c(color));
    match status {
        Done => dot.fill(c(color)).child(icon("check", 10., t.side)),
        Blocked => dot
            .fill(c(color).alpha(0.24))
            .child(icon("minus", 10., color)),
        Doing | Review | Ci => dot.linear_gradient(
            90f32.to_radians(),
            [(0., c(color)), (0.5, c(color)), (0.51, Color::TRANSPARENT)],
        ),
        _ => dot,
    }
}
pub(super) fn card(s: &State, item: &BoardTask, list: bool) -> El {
    let t = &s.theme;
    let id = item.ref_.clone();
    let cursor = s.pages.board.selection.cursor.as_ref()==Some(&id);
    let marked = s.pages.board.selection.marked.contains(&id);
    let focus_id=id.clone();
    let mut meta = line()
        .w_full()
        .gap(6.)
        .child(stage(t, item.column))
        .child(mono(&id, t.meta_font, t.muted).truncate());
    if let Some(area) = &item.module {
        meta = meta.child(hint(t, area));
    }
    if let Some(due) = &item.due {
        meta = meta.child(spring()).child(hint(t, due));
    }
    let mut tags = line().gap(5.).clip_x();
    if let Some(priority) = &item.priority {
        tags = tags.child(chip(
            t,
            priority,
            match priority.as_str() {
                "urgent" => t.error,
                "high" => t.waiting,
                "medium" => t.accent,
                _ => t.dim,
            },
        ));
    }
    for label in &item.labels {
        tags = tags.child(chip(t, label, t.muted));
    }
    if !item.subtasks.is_empty() {
        let n = item.subtasks.iter().filter(|x| x.done).count();
        tags = tags.child(hint(t, &format!("{n}/{}", item.subtasks.len())));
    }
    if let Some(pr) = &item.pr {
        tags = tags.child(chip(t, format!("#{}", pr.number), t.accent));
    }
    let text = label(&item.title, 13., 500., t.text);
    let body = if list {
        line()
            .h(46.)
            .px(10.)
            .child(stage(t, item.column))
            .child(mono(&id, t.meta_font, t.muted).max_w(148.).truncate())
            .child(flex(text.truncate()))
            .child(tags.max_w_frac(0.36))
    } else {
        col()
            .gap(8.)
            .padding(12.)
            .child(meta)
            .child(text.wrap())
            .child(tags)
    };
    body.w_full()
        .key(format!("task-card-{id}"))
        .role("button")
        .focusable(true)
        .label(&item.title)
        .radius(9.)
        .border(1., c(if cursor || marked {t.accent} else {t.border}))
        .fill(c(if marked {t.selected} else {t.elevated}))
        .hover(c(t.hover))
        .on_focus_change(move |s:&mut State,on,_| {
            if on {s.pages.board.selection.cursor=Some(focus_id.clone());}
        })
        .drag_payload(CardDrag(id.clone()))
        .on_press(move |s: &mut State, tx: &mut Tx| inspect(s, &id, tx))
}

fn move_task(s: &mut State, id: &str, status: BoardStatus, tx: &mut Tx) {
    if !s
        .pages
        .board
        .tasks
        .iter()
        .any(|task| task.ref_ == id && task.status != status)
    {
        return;
    }
    call(
        s,
        "",
        "board.update",
        json!({"ref":id,"status":status}),
        tx,
        |s, v, tx| {
            let focused=keyboard::focused_card(s,tx);
            update(s, serde_json::from_value(v)?, tx);
            if let Some(id)=focused {
                keyboard::focus(s,Some(id),tx);
            }
            Ok(())
        },
    );
}
fn update(s: &mut State, x: BoardTask, tx: &mut Tx) {
    let b = &mut s.pages.board;
    b.tasks.retain(|row| row.ref_ != x.ref_);
    b.tasks.push(x);
    if b.indexed{b.index_links();}
    if s.sample && s.page == "tasks" {
        load(s, tx);
    }
}

fn items(s: &State, rows: &[&BoardTask]) -> El {
    let t = &s.theme;
    let b = &s.pages.board;
    let mut grid = if b.list {
        scroll("task-list").padding(15.)
    } else {
        flex(
            row()
                .key("task-kanban")
                .padding(15.)
                .w_full()
                .gap(12.)
                .scroll_x(),
        )
    };
    for column in BoardStatus::ALL {
        let tasks = rows.iter().filter(|x| x.column == column);
        let count = tasks.clone().count();
        if !keyboard::column_visible(b, column) {
            continue;
        }
        let head = line()
            .w_full()
            .h(45.)
            .px(11.)
            .gap(7.)
            .child(stage(t, column))
            .child(label(name(column), 13., 600., t.text))
            .child(chip(t, count.to_string(), t.muted))
            .child(spring())
            .child(
                tool(
                    t,
                    format!("task-add-{}", column.as_str()),
                    "plus",
                    &format!("Add to {}", name(column)),
                )
                .size(23., 23.)
                .border(1., c(t.border))
                .on_press(move |s: &mut State, tx: &mut Tx| create(s, column, tx)),
            );
        let group = col()
            .key(format!("task-column-{}", column.as_str()))
            .child(head)
            .on_payload_drop_as(move |s: &mut State, id: &CardDrag, _, tx| {
                move_task(s, &id.0, column, tx)
            });
        let content = col()
            .gap(if b.list { 2. } else { 8. })
            .w_full()
            .children(tasks.map(|x| card(s, x, b.list)));
        grid = grid.child(if b.list {
            group.w_full().child(content)
        } else {
            group
                .w(0.)
                .min_w(210.)
                .grow(1.)
                .h_full()
                .radius(13.)
                .border(1., Color::WHITE.alpha(0.035))
                .fill(c(t.text).alpha(0.04))
                .child(flex(
                    content
                        .px(8.)
                        .pb(8.)
                        .key(format!("task-scroll-{}", column.as_str()))
                        .scroll(ScrollSpec::default()),
                ))
        });
    }
    grid
}

fn dashboard(s: &State) -> El {
    let b = &s.pages.board;
    let t = &s.theme;
    let mut list = scroll("tasks-summary").padding(20.).gap(10.);
    if b.section == Overview {
        let total = b.scoped().count();
        let done = b.scoped().filter(|v| v.column == Done).count();
        list = list
            .child(label(project_name(s, b.scope()), 20., 600., t.text))
            .child(note(t, &format!("{done} of {total} work items done")))
            .child(
                el().w_full().h(6.).radius(3.).fill(c(t.divider)).child(
                    el().h_full()
                        .w_frac(done as f32 / total.max(1) as f32)
                        .radius(3.)
                        .fill(c(t.idle)),
                ),
            );
        for (caption, test) in [
            ("Needs review", needs_review as fn(&BoardTask) -> bool),
            ("In progress", |r| r.column == Doing),
            ("Blocked", |r| r.column == Blocked),
            ("Recently completed", |r| r.column == Done),
        ] {
            let group = b.scoped().filter(|r| test(r));
            let count = group.clone().count();
            list = list.child(label(format!("{caption}  {count}"), 14., 600., t.text).mt(10.));
            if count == 0 {
                list = list.child(note(t, "No tasks"));
            } else {
                list = list.children(group.take(6).map(|r| card(s, r, true)));
            }
        }
    } else {
        let labels = b.section == Labels;
        let groups = b.groups(labels);
        if groups.is_empty() {
            return list.child(note(
                t,
                "Set areas and labels on work items to group them here.",
            ));
        }
        for (name, items) in groups {
            let done = items.iter().filter(|r| r.column == Done).count();
            let facet = (labels, name.to_owned());
            list = list.child(
                link(
                    t,
                    format!("task-summary-{name}"),
                    if labels { "tag" } else { "cube" },
                    name,
                    false,
                    None,
                )
                .h(54.)
                .fill(c(t.panel))
                .child(hint(t, &format!("{done}/{} done", items.len())))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    navigate(s, Work, tx);
                    s.pages.board.facet = Some(facet.clone());
                }),
            );
        }
    }
    list
}

pub(super) fn render(s: &State, narrow: bool) -> El {
    if s.pages.spaces.shared() {
        return spaces::render(s, narrow);
    }
    let b = &s.pages.board;
    let t = &s.theme;
    let rows = b.rows(s);
    let work = matches!(b.section, Work | Inbox);
    let mut top = line()
        .w_full()
        .h(t.titlebar_height)
        .px(14.)
        .child(back(s))
        .child(icon("board", 16., t.accent))
        .child(hint(t, project_name(s, b.scope())))
        .child(icon("chev-r", 13., t.dim))
        .child(label("Tasks", t.sidebar_font, 600., t.text))
        .child(spring());
    if !narrow && work {
        top = top.child(
            button(t, "tasks-all", "All columns", b.all)
                .on_press(|s: &mut State| s.pages.board.all ^= true),
        );
    }
    let mut page = pane()
        .key("private-tasks")
        .child(top.child(
            tool(t, "tasks-refresh", "refresh", "Refresh tasks").on_press(
                |s: &mut State, tx: &mut Tx| {
                    load(s, tx);
                    if s.pages.board.docs() {
                        docs::load(s, tx);
                    }
                },
            ),
        ))
        .child(rule(t));
    let (index, (_, glyph, name)) = SECTIONS
        .iter()
        .enumerate()
        .find(|(_, x)| x.0 == b.section)
        .unwrap();
    let heading = b.facet.as_ref().map_or(*name, |f| &f.1);
    let mut bar = line()
        .w_full()
        .px(14.)
        .h(47.)
        .child(
            btn(t, "tasks-section", heading)
                .px(0.)
                .child(icon(glyph, 15., t.accent))
                .child(label(heading, t.sidebar_font, 600., t.text).truncate())
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    navigate(s, SECTIONS[(index + 1) % SECTIONS.len()].0, tx)
                }),
        )
        .child(chip(t, rows.len().to_string(), t.accent))
        .child(spring());
    if work {
        if b.selection.visual() {
            bar = bar.child(chip(t,format!("Visual · {}    y Copy    p Pin",b.selection.marked.len()), t.accent));
        } else if !narrow {
            bar = bar.child(hint(t,"/ Search    c New    ? Keys"));
        }
        for (name, list) in [("Kanban", false), ("List", true)] {
            if !narrow || list != b.list {
                bar = bar.child(
                    button(t, format!("tasks-{name}"), name, b.list == list)
                        .on_press(move |s: &mut State| s.pages.board.list = list),
                );
            }
        }
        if !narrow {
            bar = bar.child(
                tool(t, "tasks-priority", "filter", "Filter by priority").on_press(
                    |s: &mut State| {
                        s.pages.board.priority = cycle(PRIORITIES, &s.pages.board.priority)
                    },
                ),
            );
            if !b.priority.is_empty() {
                bar = bar.child(
                    button(t, "tasks-clear-priority", &b.priority, true)
                        .on_press(|s: &mut State| s.pages.board.priority.clear()),
                );
            }
            bar = bar.child(
                btn(t, "tasks-sort", "Sort tasks")
                    .child(icon("sort", 14., t.muted))
                    .child(hint(t, SORTS[b.sort]))
                    .on_press(|s: &mut State| {
                        s.pages.board.sort = (s.pages.board.sort + 1) % SORTS.len()
                    }),
            );
        }
    }
    if b.section != Docs {
        bar = bar.child(
            primary(
                t,
                "task-create",
                "plus",
                if narrow { "New" } else { "Add work item" },
            )
            .on_press(|s: &mut State, tx: &mut Tx| create(s, Backlog, tx)),
        );
    }
    page = page.child(bar).child(rule(t));
    if work && let Some(toolbar) = spaces::providers::bar(s, false) {
        page = page.child(toolbar);
    }
    page = page.child(match b.section {
        Work | Inbox => spaces::providers::board(s).unwrap_or_else(|| items(s, &rows)),
        Docs => docs::render(s, narrow, spaces::providers::bar(s, true)).key("private-docs"),
        _ => dashboard(s),
    });
    if let Some(editor) = form::render(s) {
        page = page.child(editor);
    }
    page
}
