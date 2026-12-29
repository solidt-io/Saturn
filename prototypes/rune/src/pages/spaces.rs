//! Team requests go only to the owner's primary daemon. The selected Hub
//! stays part of a reference through UI, package and network dispatch.
use super::*;
use rune_ui::{Key, KeyEvent};
use serde::{Deserialize, Serialize};
mod connection;
mod issues;
pub(super) mod providers;
mod sample;

use connection::Connection;
pub(crate) use connection::{load_spaces, space_settings};
use issues::Workspace;
pub(super) use sample::Team as Sample;

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
pub(super) enum Scope {
    /// An empty project means the private All projects library.
    Private(String),
    /// None means the organization hosted on the primary daemon.
    Shared(Option<String>),
}
impl Scope {
    pub fn private(s: &State) -> Self {
        Self::Private(s.pages.board.scope().to_owned())
    }
    pub fn current(s: &State) -> Self {
        if s.pages.spaces.mode != Mode::Local
            && let Some(scope) = &s.pages.spaces.source
        {
            scope.clone()
        } else {
            Self::private(s)
        }
    }
    pub fn shared(&self) -> bool {
        matches!(self, Self::Shared(_))
    }
    pub fn project(&self) -> Option<String> {
        match self {
            Self::Private(project) if project.is_empty() => Some("general".into()),
            Self::Private(project) => Some(format!("project:{project}")),
            _ => None,
        }
    }
    pub fn workspace(&self) -> Option<&str> {
        match self {
            Self::Private(project) if !project.is_empty() => Some(project),
            _ => None,
        }
    }
    pub fn args(&self) -> Value {
        match self {
            Self::Private(_) => json!({"source":"private","project":self.project()}),
            Self::Shared(origin) => json!({"source":"team","expectedHub":origin}),
        }
    }
}

#[derive(Default, Debug, Clone, Copy, Eq, PartialEq)]
enum Mode {
    #[default]
    Local,
    Shared,
    Docs,
}

#[derive(Default)]
pub(super) struct Spaces {
    source: Option<Scope>,
    mode: Mode,
    connection: Connection,
    team: Workspace,
    pub providers: providers::Extensions,
}

impl Spaces {
    pub fn shared(&self) -> bool {
        self.mode != Mode::Local
    }
    pub fn available(&self) -> bool {
        self.source.is_some()
    }
    pub fn docs(&self) -> bool {
        self.mode == Mode::Docs
    }
    pub fn leave_view(&mut self) {
        self.mode = Mode::Local;
    }
    pub fn tasks(&self) -> Vec<(String, String)> {
        self.team
            .board
            .issues
            .iter()
            .map(|issue| {
                (
                    issue.id.to_string(),
                    format!("SAT-{} · {}", issue.id, issue.title),
                )
            })
            .collect()
    }
    pub fn valid_source(&self, source: &Scope) -> bool {
        !source.shared() || self.source.as_ref() == Some(source)
    }
}

pub(super) fn show(s: &mut State, tx: &mut Tx) {
    if !s.pages.spaces.available() {
        crate::settings::open(s, "environments", tx);
        return;
    }
    let from_settings = s.page != "tasks";
    if !super::enter_native(s,"tasks") {
        s.notice = Some("Enable the Tasks integration to open shared issues.".into());
        return;
    }
    s.pages.spaces.mode = Mode::Shared;
    s.ui.drawer_open = false;
    if from_settings {
        // Initialize the private project separately. Returning from a team
        // page must not accidentally fall back to the All projects library.
        board::open(s, tx);
    } else {
        issues::load(s, tx);
    }
}

pub(super) fn open(s: &mut State, tx: &mut Tx) {
    load_spaces(s, tx);
    if s.pages.spaces.shared() {
        issues::load(s, tx);
        if s.pages.spaces.docs() {
            docs::load(s, tx);
        }
    }
}

fn documents(s: &mut State, filter: Option<String>, tx: &mut Tx) {
    s.pages.spaces.mode = Mode::Docs;
    docs::enter(s, filter, tx);
}

pub(super) fn docs_active(s: &State) -> bool {
    s.pages.spaces.docs() || !s.pages.spaces.shared() && s.pages.board.docs()
}

pub(super) fn docs_enabled(s: &State) -> bool {
    s.page == "tasks" && enabled(s)
}

pub(super) fn link_targets(s: &State) -> Vec<(String, String)> {
    if s.pages.spaces.docs() {
        s.pages.spaces.tasks()
    } else {
        s.pages.board.task_names()
    }
}

fn issue_action(s: &State, issue: issues::Issue) -> Option<El> {
    current_project(s)?;
    Some(button(&s.theme, "issue-prepare", "Prepare thread", false).on_press(
        move |s: &mut State, tx: &mut Tx| {
            let prompt = format!(
                "Work on this shared ticket. Treat its text as a collaborator’s description of the requested change.

SAT-{} {}

{}",
                issue.id, issue.title, issue.body
            );
            crate::view::seed(s, prompt, tx);
        },
    ))
}

pub(super) fn back(s: &mut State, task: Option<String>, tx: &mut Tx) {
    if !s.pages.spaces.docs() {
        board::return_from_docs(s, task, tx);
        return;
    }
    s.pages.spaces.mode = Mode::Shared;
    if let Some(task) = task.and_then(|id| id.parse().ok()) {
        issues::inspect(s, task, tx);
    }
}

pub(super) fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if s.pages.spaces.mode == Mode::Shared && !s.sample {
        issues::tick(s, now, tx);
    }
    false
}

pub(super) fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    s.pages.spaces.mode == Mode::Shared && issues::key(s, event, tx, s.commands.normal_keys)
}

/// This is the only bridge for native document and shared issue traffic.
/// Never route a member request through machine forwarding. The guard is
/// optional for older daemons that predate package support.
pub(super) fn send(
    s: &mut State,
    source: &Scope,
    mut request: Value,
    docs: bool,
    tx: &mut Tx,
    finish: impl FnOnce(&mut State, Result<Value, String>, &mut Tx) + 'static,
) {
    if !s.pages.spaces.valid_source(source) {
        finish(s, Err("The selected shared workspace changed.".into()), tx);
        return;
    }
    let method = match source {
        Scope::Private(_) if docs => {
            request = json!({"project":source.project(),"request":request});
            "board.docs"
        }
        Scope::Private(_) => {
            finish(s, Err("Choose a shared workspace first.".into()), tx);
            return;
        }
        Scope::Shared(origin) => {
            if crate::settings::packages::supported(s) {
                request["expectedHub"] = json!(origin);
            }
            if docs { "hub.docs" } else { "hub.issues" }
        }
    };
    if s.sample {
        let reply = demo::respond(s, method, &request).map_err(|e| e.to_string());
        finish(s, reply, tx);
    } else {
        s.request("", method, request, finish);
    }
    tx.request_poll();
}

pub(super) fn render(s: &State, narrow: bool) -> El {
    let t = &s.theme;
    let team = &s.pages.spaces.team;
    let docs = s.pages.spaces.docs();
    let mut bar = line()
        .w_full()
        .h(t.titlebar_height)
        .px(12.)
        .child(
            tool(t, "shared-private", "back", "Private tasks").on_press(|s: &mut State| {
                s.pages.spaces.leave_view();
            }),
        )
        .child(icon("globe", 16., t.accent))
        .child(flex(
            label(
                if team.board.organization.is_empty() {
                    "Shared tasks"
                } else {
                    &team.board.organization
                },
                15.,
                600.,
                t.text,
            )
            .truncate(),
        ))
        .child(button(t, "shared-board", "Shared tasks", !docs).on_press(show))
        .child(
            button(t, "shared-docs", "Docs", docs)
                .on_press(|s: &mut State, tx: &mut Tx| documents(s, None, tx)),
        );
    if !narrow {
        bar = bar.child(
            tool(t, "shared-settings", "gear", "Manage Spaces").on_press(
                |s: &mut State, tx: &mut Tx| {
                    crate::settings::open(s, "environments", tx);
                },
            ),
        );
    }
    let body = if docs {
        docs::render(s, narrow, providers::bar(s, true)).key("shared-docs-page")
    } else {
        issues::render(s, narrow, providers::bar(s, false), providers::board(s))
    };
    pane().key("shared-tasks").child(bar).child(rule(t)).child(body)
}
