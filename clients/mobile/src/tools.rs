//! Machine-scoped workspaces. Methods and routes come from the bundled
//! application. Server text is only ever data. Each page owns one in-flight
//! request and verifies both its ticket and pairing before applying results.
use super::*;
use saturn_client::{ClientError, ClientResult};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use uuid::Uuid;

mod forms;
mod review;
pub(crate) mod sessions;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    #[default]
    Menu,
    Tasks,
    Issues,
    Bots,
    Usage,
    Reviews,
    Pull,
    Settled,
    History,
    Replay,
    Threads,
    Settings,
}

impl Screen {
    pub fn title(self) -> &'static str {
        match self {
            Self::Menu => "Workspace",
            Self::Tasks => "Tasks",
            Self::Issues => "Shared issues",
            Self::Bots => "Bots",
            Self::Usage => "Usage",
            Self::Reviews => "Code review",
            Self::Pull => "Pull request",
            Self::Settled => "Settled",
            Self::History => "Saved chats",
            Self::Replay => "Saved conversation",
            Self::Threads => "Threads",
            Self::Settings => "Preferences",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Task,
    Issue,
    Bot,
    Project,
    Run,
}

pub struct Form {
    pub kind: Kind,
    pub original: Value,
    pub fields: BTreeMap<&'static str, TextEdit>,
    initial: BTreeMap<&'static str, String>,
}

impl Form {
    pub fn get(&self, field: &str) -> &str {
        self.fields.get(field).map_or("", |v| &v.text)
    }
    pub fn set(&mut self, field: &'static str, value: &str) {
        self.fields.insert(field, TextEdit::new(value));
    }
    pub fn changed(&self) -> bool {
        self.fields
            .iter()
            .any(|(key, value)| self.initial.get(key) != Some(&value.text))
    }
}

#[derive(Clone)]
pub enum Confirm {
    Discard,
    RemoveBot,
    SaveOrchestrator,
    Comment,
    Run,
    Exclude(bool),
    Approve(String),
    Reviewer {
        team: bool,
        login: String,
        request: bool,
    },
    Settle,
    View(String),
    Suggestions(bool),
}

#[derive(Default)]
pub struct Tools {
    pub screen: Screen,
    pub selection: Value,
    pub data: Value,
    pub detail: Value,
    pub extras: Value,
    pub candidates: Value,
    pub current_hub: Value,
    pub query: TextEdit,
    pub filters: BTreeMap<&'static str, String>,
    pub form: Option<Form>,
    pub confirm: Option<Confirm>,
    pub grouped: bool,
    pub error: Option<String>,
    pub message: Option<String>,
    pub limit: usize,
    pub patch_file: usize,
    pub tab: usize,
    pub days: u64,
    pub job: Option<Uuid>,
    pub mutating: bool,
    reload_at: Option<Instant>,
    revisions: Option<(u64, u64)>,
    pub(crate) owner: Option<Machine>,
    online: bool,
}

impl Tools {
    pub fn filter(&self, key: &str) -> &str {
        self.filters.get(key).map_or("", String::as_str)
    }

    pub fn change_filter(&mut self, key: &'static str, value: &str) {
        self.filters.insert(key, value.into());
        if key == "project" {
            self.filters.remove("area");
        }
        self.limit = 40;
    }
}

impl State {
    pub fn workspace(&mut self) {
        let Some(machine) = self.machine.clone() else {
            return;
        };
        self.stop_speech();
        self.draft_changed();
        self.message = None;
        self.page = Page::Workspace;
        self.tools = Tools {
            owner: Some(machine),
            days: 7,
            online: true,
            ..Default::default()
        };
        self.navigate(Screen::Menu);
        self.refresh();
    }

    pub fn navigate(&mut self, screen: Screen) {
        if self.tools.mutating {
            return;
        }
        self.tools = Tools {
            screen,
            owner: self.tools.owner.take(),
            days: self.tools.days,
            limit: 40,
            grouped: true,
            ..Default::default()
        };
        self.tools.online = self.route_ready();
        self.reload_tools(false);
    }

    pub fn tools_back(&mut self) -> bool {
        if self.tools.mutating {
            self.tools.message = Some("Wait for the machine to acknowledge this change.".into());
            return true;
        }
        if self.tools.confirm.take().is_some() {
            return true;
        }
        if let Some(form) = &self.tools.form {
            if form.changed() {
                self.tools.confirm = Some(Confirm::Discard)
            } else {
                self.close_form();
            }
            return true;
        }
        match self.tools.screen {
            Screen::Menu => {
                self.tools = Tools::default();
                self.page = if self.active().is_some() {
                    Page::Chat
                } else {
                    Page::Sessions
                };
                self.refresh();
            }
            Screen::Pull => self.navigate(Screen::Reviews),
            Screen::Replay => self.navigate(Screen::History),
            _ => self.navigate(Screen::Menu),
        }
        true
    }

    pub fn tools_route(&self) -> Option<Machine> {
        let machine = self.machine.as_ref()?;
        if matches!(
            self.tools.screen,
            Screen::History | Screen::Replay | Screen::Issues
        ) {
            return self.owner(machine).map(|w| w.direct());
        }
        Some(machine.clone())
    }

    pub fn route_ready(&self) -> bool {
        !self.hidden
            && !self.offline
            && self.tools_route().is_some_and(|route| {
                self.machines
                    .iter()
                    .any(|v| v.machine == route && v.connection == Connection::Ready)
            })
    }

    pub fn poll_tools(&mut self, now: f64, tx: &mut Tx) -> bool {
        if self.page != Page::Workspace {
            return false;
        }
        if self.tools.owner != self.machine {
            self.tools = Tools::default();
            self.page = Page::Sessions;
            return true;
        }
        let online = self.route_ready();
        if online != self.tools.online {
            self.tools.online = online;
            if !online {
                self.tools.confirm = None;
                self.tools.reload_at = None;
                if !self.tools.mutating {
                    self.tools.job = None;
                }
            } else if self.tools.job.is_none() && self.tools.form.is_none() {
                self.reload_tools(false);
            }
            return true;
        }
        // The SDK increments these counters for board.changed, project
        // changes and reconnect. Keep the form intact until it is closed.
        if online
            && self.tools.screen == Screen::Tasks
            && self.tools.job.is_none()
            && self.tools.form.is_none()
            && let Some(machine) = self.current()
        {
            let versions = (machine.board_revision, machine.project_revision);
            if self
                .tools
                .revisions
                .replace(versions)
                .is_some_and(|old| old != versions)
            {
                self.reload_tools(false);
                return true;
            }
        }
        if let Some(deadline) = self.tools.reload_at {
            if deadline > Instant::now() {
                tx.wake_at(
                    now + deadline
                        .saturating_duration_since(Instant::now())
                        .as_secs_f64(),
                );
            } else if self.tools.job.is_none() {
                self.tools.reload_at = None;
                if online && self.tools.form.is_none() && self.tools.confirm.is_none() {
                    self.reload_tools(false);
                    return true;
                }
            }
        }
        false
    }

    fn route_job<R, F, Fut>(
        &mut self,
        mutation: bool,
        work: F,
        finish: impl FnOnce(&mut State, R) + Send + 'static,
    ) where
        R: Send + 'static,
        F: FnOnce(Workspace, Machine) -> Fut,
        Fut: Future<Output = ClientResult<R>> + Send + 'static,
    {
        if self.tools.mutating || self.page != Page::Workspace || self.machine != self.tools.owner {
            return;
        }
        let (Some(route), Some(owner)) = (self.tools_route(), self.machine.clone()) else {
            return;
        };
        if !self.route_ready() {
            self.tools.error = Some("Reconnect to this machine first.".into());
            return;
        }
        let (Some(client), Some(jobs)) = (self.owner(&route), &self.jobs) else {
            return;
        };
        let stamp = Uuid::new_v4();
        self.tools.job = Some(stamp);
        self.tools.error = None;
        self.tools.message = None;
        self.tools.mutating = mutation;
        self.tools.reload_at = None;
        jobs.run(work(client, route), move |s, result| {
            if s.tools.job != Some(stamp)
                || s.page != Page::Workspace
                || s.machine.as_ref() != Some(&owner)
            {
                return;
            }
            s.tools.job = None;
            s.tools.mutating = false;
            match result {
                Ok(value) => finish(s, value),
                Err(message) => s.tools.error = Some(message.to_string()),
            }
        });
    }

    fn request_tool(
        &mut self,
        mutation: bool,
        method: &'static str,
        params: Value,
        finish: impl FnOnce(&mut State, Value) + Send + 'static,
    ) {
        self.route_job(
            mutation,
            move |w, m| async move { w.request(&m, method, params).await },
            finish,
        )
    }

    pub fn reload_tools(&mut self, force: bool) {
        if self.tools.mutating || self.tools.form.is_some() || !self.route_ready() {
            return;
        }
        let save = |s: &mut State, data| s.tools.data = data;
        match self.tools.screen {
            Screen::Menu | Screen::Settings | Screen::Threads => {}
            Screen::Tasks => self.request_tool(false, "board.list", json!({}), save),
            Screen::Bots => self.request_tool(false, "bots.list", json!({}), save),
            Screen::Issues => self.fetch_issues(),
            Screen::Settled => {
                let query = self.tools.query.text.trim().to_owned();
                self.request_tool(
                    false,
                    "sessions.search",
                    json!({"query":query,"settledOnly":true,"limit":200}),
                    save,
                );
            }
            Screen::History | Screen::Replay => self.fetch_history(),
            Screen::Usage => self.fetch_usage(force),
            Screen::Reviews => {
                self.request_tool(false, "forge.get", json!({"refresh":force}), |s, data| {
                    if data["loading"] == true {
                        s.tools.reload_at = Some(Instant::now() + Duration::from_millis(1500));
                    }
                    s.tools.data = data;
                })
            }
            Screen::Pull => self.fetch_pull(),
        }
    }

    pub fn confirm_tool(&mut self) {
        if self.tools.mutating {
            return;
        }
        let Some(action) = self.tools.confirm.take() else {
            return;
        };
        match action {
            Confirm::Discard => self.close_form(),
            Confirm::SaveOrchestrator | Confirm::Run => self.save_form(true),
            Confirm::RemoveBot => self.delete_bot(),
            Confirm::Comment => self.issue_thread(true),
            Confirm::Exclude(excluded) => self.exclude_history(excluded),
            Confirm::Approve(head) => self.approve_pull(head),
            Confirm::Reviewer {
                team,
                login,
                request,
            } => self.change_review(team, login, request),
            Confirm::Settle => self.settle_session(),
            Confirm::View(id) => self.chat_view(id),
            Confirm::Suggestions(enabled) => self.suggestions(enabled),
        }
    }
}

pub fn text_field<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or("")
}
pub fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
pub fn names(list: &Value) -> String {
    rows(list)
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}
