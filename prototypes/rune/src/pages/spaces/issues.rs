//! Team issues and private Markdown tasks deliberately have separate data
//! models. A numeric team id never becomes a local board reference.
use super::*;
#[path = "issues/ui.rs"]
pub(super) mod ui;
pub(super) use ui::render;

pub const STAGES: [(&str, &str); 5] = [
    ("backlog", "Backlog"),
    ("ready", "Ready"),
    ("doing", "In progress"),
    ("review", "In review"),
    ("done", "Done"),
];
pub const PRIORITIES: [&str; 5] = ["none", "urgent", "high", "normal", "low"];
fn none() -> String {
    "none".into()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Issue {
    pub id: u64,
    pub version: u64,
    pub title: String,
    pub body: String,
    pub labels: Vec<String>,
    pub stage: String,
    pub assignee: String,
    #[serde(default = "none")]
    pub priority: String,
    #[serde(default)]
    pub parent: Option<u64>,
}

impl Issue {
    pub fn new(stage: &str) -> Self {
        Self {
            id: 0,
            version: 0,
            title: String::new(),
            body: String::new(),
            labels: vec![],
            stage: stage.into(),
            assignee: String::new(),
            priority: none(),
            parent: None,
        }
    }
    fn matches(&self, filter: &Filters) -> bool {
        if filter
            .person
            .as_deref()
            .is_some_and(|assigned| assigned != self.assignee)
            || !filter.priority.is_empty() && filter.priority != self.priority
            || !filter.label.is_empty() && !self.labels.contains(&filter.label)
        {
            return false;
        }
        if filter.query.text.is_empty() {
            return true;
        }
        let text = format!(
            "SAT-{} {} {} {} {} {} {}",
            self.id,
            self.title,
            self.body,
            self.assignee,
            self.priority,
            self.stage,
            self.labels.join(" ")
        )
        .to_lowercase();
        filter
            .query
            .text
            .to_lowercase()
            .split_whitespace()
            .all(|q| text.contains(q))
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Board {
    pub revision: String,
    pub unchanged: bool,
    pub organization: String,
    pub members: Vec<String>,
    pub issues: Vec<Issue>,
    pub activity: Vec<Value>,
    pub comments: Vec<Value>,
}

#[derive(Default)]
struct Filters {
    query: TextEdit,
    // None shows everyone. Some("") narrows to unassigned issues.
    person: Option<String>,
    priority: String,
    label: String,
}
struct Draft {
    base: Issue,
    item: Issue,
    title: TextEdit,
    body: TextEdit,
    labels: TextEdit,
    message: TextEdit,
    conflict: bool,
    discard: bool,
}
impl Draft {
    fn new(item: Issue) -> Self {
        Self {
            title: TextEdit::new(&item.title),
            body: TextEdit::new(&item.body).with_return_inserts_newline(true),
            labels: TextEdit::new(item.labels.join(", ")),
            base: item.clone(),
            item,
            message: TextEdit::new("").with_return_inserts_newline(true),
            conflict: false,
            discard: false,
        }
    }
    fn read(&self) -> Issue {
        let mut item = self.item.clone();
        item.title = self.title.text.trim().to_owned();
        item.body = self.body.text.clone();
        item.labels = self
            .labels
            .text
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .collect();
        item
    }
    fn dirty(&self) -> bool {
        self.base != self.read() || !self.message.text.trim().is_empty()
    }
}

#[derive(Default)]
pub(super) struct Workspace {
    pub board: Board,
    progress: std::collections::HashMap<u64, (usize, usize)>,
    draft: Option<Draft>,
    filters: Filters,
    first_g: Option<f64>,
    pub list: bool,
    inflight: Option<u64>,
    busy: bool,
    error: Option<String>,
    sync_error: Option<String>,
    pub(super) poll_after: f64,
}

impl Workspace {
    pub fn replace_board(&mut self, board: Board) {
        // Count each child once per snapshot. Filtering hides cards, but
        // does not change how much of a parent issue has been completed.
        self.progress.clear();
        for issue in &board.issues {
            if let Some(parent) = issue.parent {
                let (done, total) = self.progress.entry(parent).or_default();
                *total += 1;
                *done += usize::from(issue.stage == "done");
            }
        }
        self.board = board;
    }

    pub fn dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(Draft::dirty)
    }

    pub fn visible(&self) -> impl Iterator<Item = &Issue> + Clone {
        self.board
            .issues
            .iter()
            .filter(|i| i.matches(&self.filters))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    List,
    Poll,
    Thread(u64),
    Refresh(u64),
    Comment(u64),
    Save,
    Move,
}

fn request(s: &mut State, action: Action, params: Value, tx: &mut Tx) {
    let Some(source) = s.pages.spaces.source.clone() else {
        return;
    };
    let team = &mut s.pages.spaces.team;
    if team.busy || (action == Action::Poll && team.inflight.is_some()) {
        return;
    }
    s.pages.next += 1;
    let token = s.pages.next;
    team.inflight = Some(token);
    team.busy = matches!(
        action,
        Action::Save | Action::Comment(_) | Action::Refresh(_) | Action::Move
    );
    if action != Action::Poll {
        team.error = None;
    }
    let selected = source.clone();
    send(s, &source, params, false, tx, move |s, result, _| {
        if !s.pages.spaces.valid_source(&selected) {
            return;
        }
        let team = &mut s.pages.spaces.team;
        if team.inflight != Some(token) {
            return;
        }
        team.inflight = None;
        team.busy = false;
        if action == Action::Poll && team.draft.is_some() {
            return;
        }
        let result = result
            .map_err(anyhow::Error::msg)
            .and_then(|v| Ok(serde_json::from_value::<Board>(v)?));
        if result.is_ok() {
            team.sync_error = None;
        }
        match result {
            Ok(reply) if reply.unchanged => {}
            Ok(reply) => {
                if let Action::Comment(id) | Action::Thread(id) = action {
                    let Some(draft) = team.draft.as_mut().filter(|d| d.item.id == id) else {
                        return;
                    };
                    if action == Action::Comment(id) {
                        draft.message.clear();
                    }
                }
                if let Action::Refresh(id) = action
                    && let Some(item) = reply.issues.iter().find(|r| r.id == id)
                {
                    team.draft = Some(Draft::new(item.clone()));
                }
                team.replace_board(reply);
                if action == Action::Save {
                    team.draft = None;
                }
                team.error = None;
            }
            Err(error) if action == Action::Poll => {
                team.sync_error = Some(format!("Showing the last loaded board. {error:#}"));
            }
            Err(error) => {
                if action == Action::Save
                    && let Some(draft) = team.draft.as_mut()
                {
                    draft.conflict = draft.item.id != 0;
                }
                team.error = Some(format!("{error:#}"));
            }
        }
    });
}

pub(super) fn load(s: &mut State, tx: &mut Tx) {
    request(s, Action::List, json!({"action":"list"}), tx);
}

pub(super) fn tick(s: &mut State, now: f64, tx: &mut Tx) {
    let team = &mut s.pages.spaces.team;
    if team.draft.is_some() || now < team.poll_after {
        return;
    }
    team.poll_after = now + 5.;
    tx.wake_at(team.poll_after);
    if team.error.is_none() && !team.board.revision.is_empty() {
        let params = json!({"action":"poll","revision":team.board.revision});
        request(s, Action::Poll, params, tx);
    }
}

fn draft(s: &mut State) -> &mut Draft {
    s.pages
        .spaces
        .team
        .draft
        .as_mut()
        .expect("selected team issue")
}

pub(super) fn inspect(s: &mut State, id: u64, tx: &mut Tx) {
    let team = &mut s.pages.spaces.team;
    if team.busy || team.dirty() {
        team.error = Some("Finish your current issue before opening another.".into());
        return;
    }
    let Some(item) = team.board.issues.iter().find(|r| r.id == id).cloned() else {
        team.error = Some("The linked issue is unavailable. Refresh shared tasks.".into());
        return;
    };
    team.draft = Some(Draft::new(item));
    team.board.comments.clear();
    team.board.activity.clear();
    discussion(s, id, tx);
    tx.focus("issue-title", false);
}

fn discussion(s: &mut State, id: u64, tx: &mut Tx) {
    request(
        s,
        Action::Thread(id),
        json!({"action":"thread","issue":id}),
        tx,
    );
}

fn refresh(s: &mut State, id: u64, tx: &mut Tx) {
    request(
        s,
        Action::Refresh(id),
        json!({"action":"thread","issue":id}),
        tx,
    );
}

fn create(s: &mut State, stage: &str, tx: &mut Tx) {
    start(s, stage, None, tx)
}

fn start(s: &mut State, stage: &str, parent: Option<u64>, tx: &mut Tx) {
    let team = &mut s.pages.spaces.team;
    if team.busy || team.dirty() {
        return;
    }
    let mut issue = Issue::new(stage);
    issue.parent = parent;
    team.draft = Some(Draft::new(issue));
    team.error = None;
    tx.focus("issue-title", false);
}

fn close(s: &mut State) {
    let team = &mut s.pages.spaces.team;
    if team.busy {
        return;
    }
    if let Some(draft) = team.draft.as_mut()
        && !draft.discard
        && draft.dirty()
    {
        draft.discard = true;
        return;
    }
    team.draft = None;
    team.error = None;
    team.inflight = None;
}

fn save(s: &mut State, copy: bool, tx: &mut Tx) {
    let Some(d) = &s.pages.spaces.team.draft else {
        return;
    };
    if !d.message.text.trim().is_empty() {
        s.pages.spaces.team.error =
            Some("Post or clear your comment before saving the issue.".into());
        return;
    }
    let mut issue = d.read();
    if issue.title.is_empty() || issue.title.len() > 256 || issue.body.len() > 65536 {
        s.pages.spaces.team.error =
            Some("Enter a title up to 256 bytes and a description up to 64 KiB.".into());
        return;
    }
    if copy {
        issue.id = 0;
        issue.version = 0;
        issue.parent = None;
        issue.title.truncate(issue.title.floor_char_boundary(249));
        issue.title.push_str(" (copy)");
    }
    request(s, Action::Save, json!({"action":"save","issue":issue}), tx);
}

fn post(s: &mut State, tx: &mut Tx) {
    let d = draft(s);
    if d.item.id == 0 || d.message.text.trim().is_empty() {
        return;
    }
    let id = d.item.id;
    let params = json!({"action":"comment","issue":id,"body":d.message.text.trim()});
    request(s, Action::Comment(id), params, tx);
}

fn move_issue(s: &mut State, id: u64, stage: &str, tx: &mut Tx) {
    let Some(mut item) = s
        .pages
        .spaces
        .team
        .board
        .issues
        .iter()
        .find(|r| r.id == id && r.stage != stage)
        .cloned()
    else {
        return;
    };
    item.stage = stage.into();
    request(s, Action::Move, json!({"action":"save","issue":item}), tx);
}

fn linked(s: &mut State, tx: &mut Tx) {
    let d = draft(s);
    if d.dirty() {
        s.pages.spaces.team.error =
            Some("Save the issue or discard your draft before opening its documents.".into());
        return;
    }
    let id = d.item.id.to_string();
    close(s);
    documents(s, Some(id), tx);
}

fn focus_edge(s: &State, last: bool, tx: &mut Tx) {
    let team = &s.pages.spaces.team;
    let mut ids = STAGES.iter().flat_map(|(stage, _)| {
        team.visible().filter(move |r| r.stage == *stage).map(|r| r.id)
    });
    let edge = if last { ids.last() } else { ids.next() };
    if let Some(id) = edge {
        tx.focus_and_reveal(format!("shared-issue-{id}"), true);
    } else {
        tx.focus("shared-create", true);
    }
}

fn filtered(s: &mut State, tx: &mut Tx) {
    focus_edge(s, false, tx);
}

pub(super) fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx, normal: bool) -> bool {
    if s.pages.spaces.team.draft.is_some() {
        if event.key == Key::Enter && event.mods.cmd && tx.focused() == Some("issue-message") {
            post(s, tx);
            return true;
        }
        if event.is_command('s') {
            save(s, false, tx);
            return true;
        }
        if event.key == Key::Escape {
            close(s);
            return true;
        }
        return false;
    }
    let mods = event.mods;
    if mods.cmd || mods.ctrl || mods.alt || mods.logo || s.pages.spaces.team.busy {
        return false;
    }
    if tx.text_focused() || tx.text_selection().is_some() {
        return false;
    }
    let prior = s.pages.spaces.team.first_g.take();
    let mut key = &event.key;
    if let Key::Text(text) = key {
        match text.as_str() {
            "/" => {
                tx.focus("shared-search", false);
                return true;
            }
            "d" if normal && !mods.shift => {
                documents(s, None, tx);
                return true;
            }
            "c" => {
                create(s, "backlog", tx);
                return true;
            }
            "g" if normal && !mods.shift => {
                if prior.is_some_and(|deadline| tx.clock() < deadline) {
                    focus_edge(s, false, tx);
                } else {
                    s.pages.spaces.team.first_g = Some(tx.clock() + 1.);
                }
                return true;
            }
            "G" | "g" if normal && mods.shift => {
                focus_edge(s, true, tx);
                return true;
            }
            "j" if normal && !mods.shift => key = &Key::Down,
            "k" if normal && !mods.shift => key = &Key::Up,
            "h" if normal && !mods.shift => key = &Key::Left,
            "l" if normal && !mods.shift => key = &Key::Right,
            "i" if normal && !mods.shift => {
                if let Some(id) = tx.focused().and_then(|k| k.strip_prefix("shared-issue-"))
                    .and_then(|id| id.parse().ok()) {
                    inspect(s, id, tx);
                    return true;
                }
            }
            _ => {}
        }
    }
    if !matches!(key, Key::Up | Key::Down | Key::Left | Key::Right) {
        return false;
    }
    let Some(id) = tx
        .focused()
        .and_then(|k| k.strip_prefix("shared-issue-"))
        .and_then(|s| s.parse::<u64>().ok())
    else {
        if matches!(&event.key, Key::Text(_)) {
            focus_edge(s, matches!(key, Key::Up | Key::Left), tx);
            return true;
        }
        return false;
    };
    let team = &s.pages.spaces.team;
    let Some(current) = team.board.issues.iter().find(|r| r.id == id) else {
        return false;
    };
    let Some(column) = STAGES.iter().position(|(id, _)| *id == current.stage) else {
        return false;
    };
    let sign = if matches!(key, Key::Up | Key::Left) {
        -1isize
    } else {
        1
    };
    let horizontal = matches!(key, Key::Left | Key::Right);
    if event.mods.shift {
        if horizontal
            && let Some((stage, _)) = column.checked_add_signed(sign).and_then(|i| STAGES.get(i))
        {
            move_issue(s, id, stage, tx);
        }
    } else {
        let columns = |stage: &str| {
            team.board
                .issues
                .iter()
                .filter(|r| r.stage == stage && r.matches(&team.filters))
                .map(|r| r.id)
                .collect::<Vec<_>>()
        };
        let mut rows = columns(&current.stage);
        let at = rows.iter().position(|&x| x == id).unwrap_or_default();
        let target = if horizontal {
            let mut cursor = column;
            let mut next = None;
            while let Some(i) = cursor
                .checked_add_signed(sign)
                .filter(|i| *i < STAGES.len())
            {
                cursor = i;
                let choices = columns(STAGES[i].0);
                if !choices.is_empty() {
                    next = Some(
                        choices[if team.list {
                            0
                        } else {
                            at.min(choices.len() - 1)
                        }],
                    );
                    break;
                }
            }
            next
        } else {
            if team.list {
                rows = STAGES
                    .iter()
                    .flat_map(|(stage, _)| columns(stage))
                    .collect();
            }
            rows.iter()
                .position(|&x| x == id)
                .and_then(|i| i.checked_add_signed(sign))
                .and_then(|i| rows.get(i))
                .copied()
        };
        if let Some(target) = target {
            tx.focus_and_reveal(format!("shared-issue-{target}"), true);
        }
    }
    true
}
