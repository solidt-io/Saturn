use super::*;
use serde::{Deserialize, Serialize};

#[path = "../../../../prototypes/rune/src/pages/spaces/issues.rs"]
mod issues;

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
pub(super) enum Scope {
    Shared(Option<String>),
}
impl Scope {
    pub fn current(s: &State) -> Self {
        s.pages.spaces.source.clone().unwrap_or(Self::Shared(None))
    }

    pub fn shared(&self) -> bool {
        matches!(self, Self::Shared(_))
    }
}

#[derive(Default)]
pub(crate) struct Spaces {
    source: Option<Scope>,
    pub docs: bool,
    team: issues::Workspace,
}

impl Spaces {
    fn valid_source(&self, source: &Scope) -> bool {
        self.source.as_ref() == Some(source)
    }
}

pub(crate) fn join(s: &mut State, member: Member, board: Value, tx: &mut Tx) -> Result<(), String> {
    let board: issues::Board =
        serde_json::from_value(board).map_err(|_| "Invalid team response.")?;
    if board.unchanged || board.organization.is_empty() || board.members.is_empty() {
        return Err("The server returned no team. Verify the server address.".into());
    }
    s.pages = Default::default();
    s.pages.spaces.source = Some(Scope::Shared(Some(member.server().to_owned())));
    s.pages.spaces.team.replace_board(board);
    s.pages.spaces.team.list = s.list;
    s.login.address.replace_text(member.server());
    s.member = Some(member);
    if let Some(id) = preferences::initial_page() {
        #[cfg(target_arch = "wasm32")]
        {
            s.pages.page_hash = Some(id);
        }
        s.pages.spaces.docs = true;
        docs::open_initial(s, id, tx);
    }
    Ok(())
}

pub(super) fn send(
    s: &mut State,
    source: &Scope,
    request: Value,
    docs: bool,
    tx: &mut Tx,
    finish: impl FnOnce(&mut State, Result<Value, String>, &mut Tx) + 'static,
) {
    let Some(member) = s.member.clone().filter(|m| {
        s.pages.spaces.valid_source(source)
            && matches!(source, Scope::Shared(Some(origin)) if origin == m.server())
    }) else {
        finish(s, Err("Sign in to this team to continue.".into()), tx);
        return;
    };
    let resource = if docs {
        Resource::Docs
    } else {
        Resource::Issues
    };
    requests::post(s, member, resource, request, tx, finish);
}

pub(super) fn docs_active(s: &State) -> bool {
    s.pages.spaces.docs
}
pub(super) fn docs_enabled(s: &State) -> bool {
    s.member.is_some()
}

pub(super) fn link_targets(s: &State) -> Vec<(String, String)> {
    s.pages
        .spaces
        .team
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

fn issue_action(s: &State, issue: issues::Issue) -> Option<El> {
    Some(
        button(&s.theme, "issue-copy-text", "Copy issue", false).on_press(
            move |s: &mut State, tx: &mut Tx| {
                tx.copy(&format!(
                    "SAT-{} {}\n\n{}",
                    issue.id, issue.title, issue.body
                ));
                s.notice = Some("Copied this issue.".into());
            },
        ),
    )
}

fn documents(s: &mut State, filter: Option<String>, tx: &mut Tx) {
    s.pages.spaces.docs = true;
    docs::enter(s, filter, tx);
}

pub(super) fn back(s: &mut State, task: Option<String>, tx: &mut Tx) {
    s.pages.spaces.docs = false;
    if let Some(id) = task.and_then(|id| id.parse().ok()) {
        issues::inspect(s, id, tx);
    } else {
        issues::load(s, tx);
    }
}

pub(super) fn dirty(s: &State) -> bool {
    s.pages.spaces.team.dirty()
}

pub(crate) fn focus(s: &mut State, focused: bool, tx: &mut Tx) {
    if focused && s.member.is_some() && !s.pages.spaces.docs {
        s.pages.spaces.team.poll_after = 0.;
        tx.request_poll();
    }
}

pub(super) fn poll(s: &mut State, now: f64, tx: &mut Tx) {
    if s.pages.spaces.team.list != s.list {
        s.list = s.pages.spaces.team.list;
        s.remember();
    }
    #[cfg(target_arch = "wasm32")]
    if web_sys::window()
        .and_then(|window| window.document())
        .is_some_and(|document| document.hidden())
    {
        return;
    }
    issues::tick(s, now, tx);
}
pub(super) fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    issues::key(s, event, tx, true)
}

pub(super) fn render(s: &State, narrow: bool) -> El {
    let t = &s.theme;
    let spaces = &s.pages.spaces;
    let bar = line()
        .w_full()
        .h(t.titlebar_height)
        .px(14.)
        .child(icon("globe", 16., t.accent))
        .child(flex(
            label(&spaces.team.board.organization, 15., 600., t.text).truncate(),
        ))
        .child(
            button(t, "shared-board", "Tasks", !spaces.docs)
                .on_press(|s: &mut State, tx: &mut Tx| back(s, None, tx)),
        )
        .child(
            button(t, "shared-docs", "Docs", spaces.docs)
                .on_press(|s: &mut State, tx: &mut Tx| documents(s, None, tx)),
        );
    let body = if spaces.docs {
        docs::render(s, narrow, None)
    } else {
        issues::render(s, narrow, None, None)
    };
    flex(pane().key("spaces-workspace"))
        .child(bar)
        .child(rule(t))
        .child(body)
}
