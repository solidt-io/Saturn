//! Freeze only reviewed text. A new Ask-first chat starts in its own worktree.
use super::*;
use crate::sidebar::repo_origin;
use saturn_base::protocol::AgentDef;
mod git;
pub(super) use git::release;

#[derive(Default)]
pub(super) struct Transfer {
    from: String,
    source: Option<Session>,
    note: String,
    messages: Vec<Message>,
    instruction: TextEdit,
    choice: Option<Destination>,
    agents: Vec<AgentDef>,
    agent: usize,
    branches: Vec<String>,
    branch: usize,
    revision: u64,
    busy: Option<String>,
    ambiguous: bool,
    page: usize,
    include: bool,
    prepared: Option<git::Prepared>,
}
struct Message {
    role: &'static str,
    text: String,
    selected: bool,
}
#[derive(Clone, PartialEq, Eq)]
struct Destination {
    name: String,
    machine: String,
    project: String,
    repo: String,
    same: bool,
}

fn excerpts(copy: &Value) -> Vec<Message> {
    copy["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let role = match row["kind"].as_str()? {
                "user" => "User",
                "assistant" => "Assistant",
                _ => return None,
            };
            let text = row["text"].as_str()?;
            let text = if role == "User" { crate::chat::visible_prompt(text) } else { text };
            (!text.trim().is_empty()).then(|| Message {
                role,
                text: text.into(),
                selected: true,
            })
        })
        .collect()
}
fn prompt(state: &Transfer) -> Option<String> {
    let instruction = state.instruction.text.trim();
    if instruction.is_empty() {
        return None;
    }
    let selected = state
        .messages
        .iter()
        .filter(|m| m.selected)
        .map(|m| format!("{}: {}", m.role, m.text))
        .collect::<Vec<_>>();
    if selected.is_empty() {
        return None;
    }
    let context = selected
        .join("\n\n")
        .lines()
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    Some(format!(
        "{instruction}\n\nSelected conversation messages for context only:\n\n{context}"
    ))
}
fn start(s: &mut State, machine: &str, source: Option<Session>, tx: &mut Tx) {
    release(s);
    terminal::close_via(s, tx);
    s.environments.reset(Some(Dialog::Transfer));
    s.environments.transfer = Transfer {
        from: machine.to_owned(),
        source,
        instruction: TextEdit::new(
            "Continue this conversation. Check the destination checkout before making changes and ask about any missing work.",
        ),
        ..Default::default()
    };
    tx.focus_when_shown("environments-dialog", false);
}
fn received(s: &mut State, messages: Vec<Message>, note: String) {
    let state = &mut s.environments.transfer;
    state.note = note;
    state.messages = messages;
    if state.messages.is_empty() {
        fail(s, "No saved conversation text is available.");
    }
}
fn raw_id(id: &str) -> &str {
    id.strip_prefix('@')
        .and_then(|v| v.split_once(':'))
        .map_or(id, |(_, raw)| raw)
}
pub(super) fn saved(s: &mut State, machine: &str, id: &str, copy: &Value, tx: &mut Tx) {
    if s.sample || !can_close(s) {
        return;
    }
    let source = s
        .sessions
        .iter()
        .find(|r| s.machine(&r.id) == machine && raw_id(&r.id) == id)
        .cloned();
    start(s, machine, source, tx);
    let at = copy["at"]
        .as_i64()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|at| format!(" · {}", at.format("%Y-%m-%d %H:%M UTC")))
        .unwrap_or_default();
    received(s, excerpts(copy), format!("Hub copy{at}"));
}
pub(super) fn live(s: &mut State, id: &str, tx: &mut Tx) {
    if s.sample || !can_close(s) {
        return;
    }
    let Some(source) = s
        .sessions
        .iter()
        .find(|r| r.id == id && r.view == SessionView::Chat)
        .cloned()
    else {
        return;
    };
    let from = s.machine(id).to_owned();
    start(s, &from, Some(source), tx);
    let id = id.to_owned();
    let machine = from.clone();
    request(s, &from, "chat.get", json!({"id":id}), move |s, r, _| {
        if let Ok(copy) = r
            && copy["sessionId"] == id
        {
            let excerpts = excerpts(&copy);
            if !excerpts.is_empty() {
                let caption = if copy["busy"] == true || copy["ready"] != true {
                    "In progress · response may be incomplete"
                } else {
                    "Conversation snapshot"
                };
                return received(s, excerpts, caption.into());
            }
        }
        let visible = crate::chat::saved_messages(s, &id)
            .as_ref()
            .map(excerpts)
            .unwrap_or_default();
        if !visible.is_empty() {
            return received(s, visible, "Last visible text · may be incomplete".into());
        }
        if machine.is_empty() {
            return fail(
                s,
                "No chat text available. Reconnect and open the conversation first.",
            );
        }
        request(
            s,
            "",
            "hub.history.read",
            json!({"name":machine,"session":raw_id(&id)}),
            |s, r, _| {
                received(
                    s,
                    r.ok().as_ref().map(excerpts).unwrap_or_default(),
                    "Hub copy".into(),
                );
            },
        );
    });
    tx.request_poll();
}

pub(super) fn can_close(s: &State) -> bool {
    s.environments.transfer.busy.is_none()
}
pub(super) fn detached(s: &mut State, key: &str, tx: &mut Tx) {
    let state = &s.environments.transfer;
    if state.choice.as_ref().is_some_and(|d| d.machine == key) || state.from == key {
        s.environments.transfer.busy = None;
        close(s, tx);
        s.error =
            Some("The transfer was interrupted. Check the destination before retrying.".into());
    }
}

fn destinations(s: &State) -> Vec<Destination> {
    let state = &s.environments.transfer;
    let origin = state.source.as_ref().and_then(|src| {
        let repo = s
            .projects
            .iter()
            .find(|p| p.id == src.project_id)?
            .repos
            .iter()
            .find(|r| r.name == src.repo)?;
        repo_origin(repo.remote.as_deref()?)
    });
    let mut list = vec![];
    for project in &s.projects {
        let key = s.machine(&project.id);
        if key == state.from {
            continue;
        }
        let Some(m) = s.machines.iter().find(|m| m.key == key && m.online) else {
            continue;
        };
        for repo in &project.repos {
            let same = origin.is_some() && origin == repo.remote.as_deref().and_then(repo_origin);
            list.push(Destination {
                name: format!("{} · {} / {}", m.name, project.name, repo.name),
                machine: key.into(),
                project: project.id.clone(),
                repo: repo.name.clone(),
                same,
            });
        }
    }
    list.sort_by_key(|d| !d.same);
    list
}
fn fail(s: &mut State, message: impl Into<String>) {
    s.environments.transfer.busy = None;
    s.environments
        .errors
        .insert("transfer".into(), message.into());
}
fn choose(s: &mut State, dest: Destination, tx: &mut Tx) {
    if !can_close(s) {
        return;
    }
    release(s);
    s.environments.errors.clear();
    let state = &mut s.environments.transfer;
    state.revision = state.revision.wrapping_add(1);
    let revision = state.revision;
    state.branches.clear();
    state.agents.clear();
    state.agent = 0;
    state.include = false;
    state.branch = 0;
    state.choice = Some(dest.clone());
    request(
        s,
        &dest.machine,
        "agents.list",
        json!({}),
        move |s, r, _| {
            let state = &mut s.environments.transfer;
            if revision != state.revision {
                return;
            }
            let Some(mut rows) = r
                .ok()
                .and_then(|v| serde_json::from_value::<Vec<AgentDef>>(v).ok())
            else {
                return fail(s, "Could not load agents.");
            };
            rows.retain(|a| a.chat.is_some() && a.installed != Some(false));
            if rows.is_empty() {
                return fail(s, "Install a chat agent on this machine first.");
            }
            state.agent = rows
                .iter()
                .position(|a| Some(&a.name) == state.source.as_ref().and_then(|r| r.agent.as_ref()))
                .unwrap_or_default();
            state.agents = rows;
        },
    );
    request(
        s,
        &dest.machine,
        "projects.branches",
        json!({"id":dest.project,"repo":dest.repo}),
        move |s, r, _| {
            let state = &mut s.environments.transfer;
            if revision != state.revision {
                return;
            }
            let Ok(data) = r else {
                return fail(s, "Could not load destination branches.");
            };
            state.branches = data["branches"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            state.branch = [
                state.source.as_ref().and_then(|r| r.branch.as_deref()),
                data["default"].as_str(),
                data["current"].as_str(),
            ]
            .into_iter()
            .flatten()
            .find_map(|branch| state.branches.iter().position(|x| x == branch))
            .unwrap_or_default();
            if state.branches.is_empty() {
                fail(s, "Choose a project with an available Git branch.");
            }
        },
    );
    tx.request_poll();
}
fn payload(s: &State) -> Option<(String, Value)> {
    let state = &s.environments.transfer;
    let dest = state.choice.as_ref()?;
    if !destinations(s).contains(dest) {
        return None;
    }
    let agent = state.agents.get(state.agent)?;
    let model = state
        .source
        .as_ref()
        .filter(|src| src.agent.as_ref() == Some(&agent.name))
        .and_then(|src| src.model.as_ref())
        .filter(|model| agent.models.contains(*model))
        .or_else(|| agent.models.first())
        .map(String::as_str)
        .unwrap_or_default();
    Some((
        dest.machine.clone(),
        json!({"projectId":dest.project,"repo":dest.repo,"agent":agent.name,"model":model,
        "worktree":true,"base":state.branches.get(state.branch)?,"access":"ask","view":"chat","prompt":prompt(state)?}),
    ))
}

fn submit(s: &mut State, tx: &mut Tx) {
    if !can_close(s) || s.environments.transfer.ambiguous {
        return;
    }
    let Some((machine, payload)) = payload(s) else {
        return fail(s, "Review the destination and select a message first.");
    };
    s.environments.errors.clear();
    if s.environments.transfer.include {
        git::submit(s, payload);
    } else {
        compose(s, machine, payload);
    }
    tx.request_poll();
}
fn compose(s: &mut State, machine: String, payload: Value) {
    s.environments.errors.clear();
    s.environments.transfer.busy = Some("Starting chat…".into());
    let host = machine.clone();
    request(s, &machine, "compose.start", payload, move |s, r, tx| {
        s.environments.transfer.busy = None;
        match r {
            Ok(data) => {
                close(s, tx);
                s.open_reply(&host, Ok(data), tx);
            }
            Err(error) => {
                s.environments.transfer.ambiguous = true;
                fail(
                    s,
                    format!("{error} Check the destination before starting another chat."),
                );
            }
        }
    });
}

const PAGE: usize = 10;
pub(super) fn view(s: &State) -> El {
    let t = &s.theme;
    let state = &s.environments.transfer;
    let mut body=col().w_full().gap(10.).child(title("Send to machine",t))
        .child(intro("Start a separate Ask-first chat in a new worktree. Only reviewed messages go into the prompt. The source session and its processes stay on the original machine.",t));
    if let Some(busy) = &state.busy {
        return body.child(label(busy, 14., 500., t.accent));
    }
    if state.messages.is_empty() {
        if s.environments.pending > 0 {
            body = body.child(intro("Loading conversation…", t));
        }
        return body.child(done(t));
    }
    let source = s
        .machines
        .iter()
        .find(|m| m.key == state.from)
        .map_or(state.from.as_str(), |m| m.name.as_str());
    body = body.child(label(format!("{source} · {}", state.note), 12., 500., t.muted).wrap());
    let dests = destinations(s);
    if dests.is_empty() {
        body = body.child(intro(
            "Connect another machine and add a Git project there.",
            t,
        ));
    }
    let mut choices = row().gap(5.).w_full().flex_wrap();
    for (i, dest) in dests.into_iter().enumerate() {
        let name = if dest.same {
            format!("{} · Same repository", dest.name)
        } else {
            dest.name.clone()
        };
        let choice = pill(
            format!("send-project-{i}"),
            &name,
            t,
            state.choice.as_ref() == Some(&dest),
            true,
        )
        .on_press(move |s: &mut State, tx: &mut Tx| choose(s, dest.clone(), tx));
        choices = choices.child(choice);
    }
    body = body.child(choices);
    if state.choice.is_some() {
        let mut agents = row()
            .w_full()
            .gap(6.)
            .center_y()
            .flex_wrap()
            .child(label("Agent", 12., 500., t.muted));
        for (i, a) in state.agents.iter().enumerate() {
            agents = agents.child(
                pill(
                    format!("send-agent-{i}"),
                    &a.name,
                    t,
                    state.agent == i,
                    true,
                )
                .on_press(move |s: &mut State| s.environments.transfer.agent = i),
            );
        }
        let mut branches = row().w_full().gap(6.).center_y().flex_wrap().child(label(
            "Start from",
            12.,
            500.,
            t.muted,
        ));
        for (i, b) in state.branches.iter().enumerate() {
            branches = branches.child(
                pill(format!("send-branch-{i}"), b, t, state.branch == i, true).on_press(
                    move |s: &mut State| {
                        release(s);
                        s.environments.transfer.branch = i;
                    },
                ),
            );
        }
        body = body
            .child(agents)
            .child(branches.max_h(85.).scroll(ScrollSpec {
                stick_bottom: false,
            }))
            .child(git::panel(s));
    }
    body = body
        .child(label("Next instruction", 12., 600., t.text))
        .child(
            field(
                t,
                "send-instruction",
                "Next instruction",
                &state.instruction,
                "Enter an instruction",
            )
            .w_full()
            .on_edit(|s: &mut State| &mut s.environments.transfer.instruction),
        );
    let selected = state.messages.iter().filter(|m| m.selected).count();
    let mut summary = row()
        .w_full()
        .center_y()
        .gap(6.)
        .child(label(
            format!("{selected} / {} messages", state.messages.len()),
            12.,
            500.,
            t.text,
        ))
        .child(spring());
    for (name, on) in [("All", true), ("None", false)] {
        summary = summary.child(pill(format!("send-{name}"), name, t, false, true).on_press(
            move |s: &mut State| {
                for msg in &mut s.environments.transfer.messages {
                    msg.selected = on;
                }
            },
        ));
    }
    if state.page > 0 {
        summary = summary.child(
            pill("send-prev", "Previous", t, false, true)
                .on_press(|s: &mut State| s.environments.transfer.page -= 1),
        );
    }
    if (state.page + 1) * PAGE < state.messages.len() {
        summary = summary.child(
            pill("send-next", "Next", t, false, true)
                .on_press(|s: &mut State| s.environments.transfer.page += 1),
        );
    }
    body = body.child(summary);
    let mut messages = col()
        .key(format!("transfer-messages-{}", state.page))
        .w_full()
        .gap(9.)
        .max_h(245.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for (i, message) in state
        .messages
        .iter()
        .enumerate()
        .skip(state.page * PAGE)
        .take(PAGE)
    {
        messages = messages.child(
            row()
                .w_full()
                .gap(9.)
                .child(
                    pill(
                        format!("send-message-{i}"),
                        message.role,
                        t,
                        message.selected,
                        true,
                    )
                    .on_press(move |s: &mut State| {
                        if let Some(item) = s.environments.transfer.messages.get_mut(i) {
                            item.selected = !item.selected;
                        }
                    }),
                )
                .child(
                    label(&message.text, 12., 400., t.text)
                        .grow(1.)
                        .shrink()
                        .min_w(0.)
                        .wrap(),
                ),
        );
    }
    let mut actions = row()
        .w_full()
        .gap(8.)
        .child(spring())
        .child(pill("send-close", "Cancel", t, false, false).on_press(close));
    if !state.ambiguous && payload(s).is_some() {
        let caption = if state.include && state.prepared.is_none() {
            "Review Git snapshot"
        } else {
            "Send and open chat"
        };
        actions = actions.child(pill("send-start", caption, t, true, false).on_press(submit));
    }
    body.child(messages).child(actions)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_selected_dialogue_can_leave_the_machine() {
        let mut copy = json!({"items":[{"kind":"user","text":"first\nsecond"},{"kind":"tool","text":"private"},
            {"kind":"assistant","text":"omitted"},{"kind":"reasoning","text":"hidden"},{"kind":"user","text":" "}]});
        let mut state = Transfer {
            messages: excerpts(&copy),
            instruction: TextEdit::new("Continue"),
            ..Default::default()
        };
        assert_eq!(state.messages.len(), 2);
        state.messages[1].selected = false;
        copy["items"][0]["text"] = "late edit".into();
        assert_eq!(
            prompt(&state).unwrap(),
            "Continue\n\nSelected conversation messages for context only:\n\n> User: first\n> second"
        );
        state.messages[0].selected = false;
        assert!(prompt(&state).is_none());
    }
}
