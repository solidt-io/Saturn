//! Lets the threads of an orchestrator bot see and steer sessions on this machine and on every machine the Hub
//! connects to. Actions are prepared first and only run after the user has written to the thread again, so the
//! model cannot agree on the user's behalf.
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use saturn_base::protocol::{
    AgentDef, ApprovalDecision, ChatAnswers, ChatApproval, ChatItem, ChatState, ChatStatus,
    Project, Session, SessionView,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::core::{Core, R};
use crate::util::{id, now, title_from};

pub(crate) const SKILL: &str = include_str!("orchestrator.md");
const READ_TIMEOUT: Duration = Duration::from_secs(15);
const START_TIMEOUT: Duration = Duration::from_secs(90);
const EXPIRES: i64 = 15 * 60_000;
const RECENT: i64 = 7 * 24 * 3_600_000;
const MAX_SESSIONS: usize = 40;
const MAX_TEXT: usize = 65_536;

#[derive(Default)]
pub struct Orchestrator(Mutex<State>);

#[derive(Default)]
struct State {
    /// How many messages the user has sent to each chat since saturnd started.
    turns: HashMap<String, u64>,
    pending: HashMap<String, Pending>,
}

struct Pending {
    parent: String,
    turn: u64,
    created: i64,
    machine: Machine,
    action: Action,
}

#[derive(Clone)]
struct Machine {
    name: String,
    /// The Hub's key for this pairing; None for the machine saturnd runs on.
    key: Option<String>,
}

#[derive(Clone)]
enum Action {
    Start {
        project: Project,
        agent: String,
        model: String,
        prompt: String,
        worktree: bool,
    },
    Send {
        session: Session,
        text: String,
    },
    Stop {
        session: Session,
    },
    Approve {
        session: Session,
        approval: ChatApproval,
        decision: ApprovalDecision,
    },
    Answer {
        session: Session,
        approval: ChatApproval,
        answers: ChatAnswers,
    },
}

#[derive(Deserialize)]
struct Read {
    machine: String,
    session: String,
    messages: Option<usize>,
}

#[derive(Deserialize)]
struct Propose {
    machine: String,
    #[serde(flatten)]
    request: Request,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
enum Request {
    Start {
        project: String,
        agent: String,
        model: Option<String>,
        prompt: String,
        worktree: Option<bool>,
    },
    Send {
        session: String,
        text: String,
    },
    Stop {
        session: String,
    },
    Approve {
        session: String,
        approval: String,
        decision: ApprovalDecision,
    },
    Answer {
        session: String,
        approval: String,
        answers: ChatAnswers,
    },
}

impl Orchestrator {
    pub fn user_wrote(&self, session: &str) {
        let mut st = self.0.lock().unwrap();
        *st.turns.entry(session.to_owned()).or_default() += 1;
    }

    fn prepare(&self, parent: &str, machine: Machine, action: Action) -> String {
        let mut st = self.0.lock().unwrap();
        let time = now();
        st.pending.retain(|_, p| time - p.created < EXPIRES);
        let turn = st.turns.get(parent).copied().unwrap_or(0);
        let key = id();
        st.pending.insert(
            key.clone(),
            Pending {
                parent: parent.to_owned(),
                turn,
                created: time,
                machine,
                action,
            },
        );
        key
    }

    /// Takes the action out, so an uncertain outcome is never repeated by confirming twice.
    fn claim(&self, parent: &str, action: &str) -> R<(Machine, Action)> {
        let mut st = self.0.lock().unwrap();
        let turn = st.turns.get(parent).copied().unwrap_or(0);
        let p = st
            .pending
            .get(action)
            .filter(|p| p.parent == parent && now() - p.created < EXPIRES)
            .ok_or_else(|| {
                anyhow::anyhow!("Unknown, expired or already used action. Prepare it again.")
            })?;
        anyhow::ensure!(
            turn > p.turn,
            "The user has not replied yet. Tell them what will happen, ask for a yes and end your turn."
        );
        let p = st.pending.remove(action).unwrap();
        Ok((p.machine, p.action))
    }
}

fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}… [cut short]", &text[..at]),
        None => text.to_owned(),
    }
}

/// Boxed because saturnd's dispatcher calls this module, which calls the dispatcher again for the local machine.
fn local(
    c: Arc<Core>,
    method: &'static str,
    params: Value,
) -> Pin<Box<dyn Future<Output = R<Value>> + Send>> {
    Box::pin(async move { c.handle(method, params).await })
}

impl Machine {
    fn find(c: &Core, name: &str) -> R<Self> {
        if name == c.config().machine {
            return Ok(Self {
                name: name.to_owned(),
                key: None,
            });
        }
        let key = c.relay.key(name).map_err(|_| {
            anyhow::anyhow!("No machine named {name}. sessions_overview lists them.")
        })?;
        Ok(Self {
            name: name.to_owned(),
            key: Some(key),
        })
    }

    async fn call<T: DeserializeOwned>(
        &self,
        c: &Arc<Core>,
        method: &'static str,
        params: Value,
        limit: Duration,
    ) -> R<T> {
        let work = async {
            match &self.key {
                None => local(c.clone(), method, params).await,
                Some(key) => c.relay.worker(&self.name, key)?.call(method, params).await,
            }
        };
        let reply = tokio::time::timeout(limit, work)
            .await
            .map_err(|_| anyhow::anyhow!("{} did not answer in time", self.name))??;
        Ok(serde_json::from_value(reply)?)
    }

    async fn session(&self, c: &Arc<Core>, sid: &str) -> R<Session> {
        let list: Vec<Session> = self
            .call(c, "sessions.list", json!({}), READ_TIMEOUT)
            .await?;
        let s = list
            .into_iter()
            .find(|s| s.id == sid)
            .ok_or_else(|| anyhow::anyhow!("No open session {sid} on {}", self.name))?;
        anyhow::ensure!(
            s.view == SessionView::Chat,
            "That session is a terminal. Only chats can be read or steered."
        );
        Ok(s)
    }

    async fn chat(&self, c: &Arc<Core>, sid: &str) -> R<ChatState> {
        self.call(c, "chat.get", json!({"id": sid}), READ_TIMEOUT)
            .await
    }

    async fn approval(&self, c: &Arc<Core>, sid: &str, approval: &str) -> R<ChatApproval> {
        self.chat(c, sid)
            .await?
            .approvals
            .into_iter()
            .find(|a| a.id == approval)
            .ok_or_else(|| anyhow::anyhow!("The session no longer waits for this"))
    }

    async fn overview(&self, c: &Arc<Core>) -> R<Value> {
        let get = |method| self.call(c, method, json!({}), READ_TIMEOUT);
        let (projects, agents, sessions, statuses) = tokio::join!(
            self.call::<Vec<Project>>(c, "projects.list", json!({}), READ_TIMEOUT),
            self.call::<Vec<AgentDef>>(c, "agents.list", json!({}), READ_TIMEOUT),
            self.call::<Vec<Session>>(c, "sessions.list", json!({}), READ_TIMEOUT),
            get("chat.statuses"),
        );
        let (projects, agents) = (projects?, agents?);
        let statuses: HashMap<String, ChatStatus> = serde_json::from_value::<Vec<ChatStatus>>(statuses?)?
            .into_iter()
            .map(|s| (s.session_id.clone(), s))
            .collect();
        let own = |s: &Session| self.key.is_none() && is_orchestrator(c, &s.id);
        let mut sessions: Vec<_> = sessions?
            .into_iter()
            .filter(|s| s.view == SessionView::Chat && !own(s))
            .map(|s| {
                let live = statuses.get(&s.id);
                let waiting = live.is_some_and(|l| !l.approvals.is_empty());
                let busy = live.is_some_and(|l| l.busy);
                (waiting, busy, s)
            })
            .filter(|(waiting, busy, s)| {
                *waiting
                    || (s.parent_id.is_none() && (*busy || now() - s.last_activity < RECENT))
            })
            .collect();
        sessions.sort_by_key(|(waiting, busy, s)| (!waiting, !busy, -s.last_activity));
        let omitted = sessions.len().saturating_sub(MAX_SESSIONS);
        let sessions: Vec<Value> = sessions
            .into_iter()
            .take(MAX_SESSIONS)
            .map(|(waiting, busy, s)| {
                let waits: Vec<&str> = statuses
                    .get(&s.id)
                    .map(|l| l.approvals.iter().map(|a| a.title.as_str()).collect())
                    .unwrap_or_default();
                json!({
                    "session": s.id,
                    "title": s.title,
                    "project": projects.iter().find(|p| p.id == s.project_id).map(|p| &p.name),
                    "branch": s.branch,
                    "agent": s.agent,
                    "status": if waiting { "waiting for the user" } else if busy { "working" } else { "idle" },
                    "waitsFor": waits,
                    "minutesSinceActivity": (now() - s.last_activity).max(0) / 60_000,
                })
            })
            .collect();
        Ok(json!({
            "machine": self.name,
            "projects": projects.iter().filter(|p| p.id != "wiki").map(|p| &p.name).collect::<Vec<_>>(),
            "agents": agents
                .iter()
                .filter(|a| a.chat.is_some() && a.installed != Some(false))
                .map(|a| json!({"agent": a.name, "models": a.models}))
                .collect::<Vec<_>>(),
            "sessions": sessions,
            "olderSessionsOmitted": omitted,
        }))
    }
}

fn is_orchestrator(c: &Core, session: &str) -> bool {
    crate::handlers::bots::orchestrates(c, session)
}

async fn overview(c: &Arc<Core>) -> Value {
    let me = c.config().machine;
    let mut machines = vec![Machine {
        name: me.clone(),
        key: None,
    }];
    let mut offline = vec![];
    for m in c.relay.list().as_array().into_iter().flatten() {
        let name = m["name"].as_str().unwrap_or_default();
        match c.relay.key(name) {
            Ok(key) if m["online"] == true && name != me => machines.push(Machine {
                name: name.to_owned(),
                key: Some(key),
            }),
            _ => offline.push(name.to_owned()),
        }
    }
    let found = futures_util::future::join_all(machines.iter().map(|m| async move {
        m.overview(c)
            .await
            .unwrap_or_else(|e| json!({"machine": m.name, "error": e.to_string()}))
    }))
    .await;
    json!({"machines": found, "unreachable": offline})
}

async fn read(c: &Arc<Core>, a: Read) -> R<Value> {
    let machine = Machine::find(c, &a.machine)?;
    let session = machine.session(c, &a.session).await?;
    let chat = machine.chat(c, &a.session).await?;
    let mut messages: Vec<Value> = chat
        .items
        .iter()
        .rev()
        .filter_map(|i| match i {
            ChatItem::User { text, .. } => Some(("user", text)),
            ChatItem::Assistant { text, .. } => Some(("agent", text)),
            ChatItem::Notice { text, .. } => Some(("notice", text)),
            _ => None,
        })
        .take(a.messages.unwrap_or(4).clamp(1, 20))
        .map(|(from, text)| json!({"from": from, "text": cut(text, 6000)}))
        .collect();
    messages.reverse();
    Ok(json!({
        "title": session.title,
        "loading": !chat.ready,
        "working": chat.busy,
        "waitsFor": chat.approvals,
        "messages": messages,
    }))
}

fn check_answers(approval: &ChatApproval, answers: &ChatAnswers) -> R<()> {
    anyhow::ensure!(
        !approval.questions.is_empty(),
        "This is a request for approval, not a question. Use session_approve."
    );
    anyhow::ensure!(
        !approval.questions.iter().any(|q| q.secret),
        "The session asks for a secret. The user must enter it in that chat."
    );
    anyhow::ensure!(
        !answers.is_empty() && answers.values().all(|v| !v.is_empty()),
        "Answer at least one question"
    );
    for (question, picked) in answers {
        let q = approval
            .questions
            .iter()
            .find(|q| q.id == *question)
            .ok_or_else(|| anyhow::anyhow!("Unknown question {question}"))?;
        anyhow::ensure!(
            q.multi || picked.len() == 1,
            "Pick one answer to: {}",
            q.question
        );
        anyhow::ensure!(
            q.other
                || q.options.is_empty()
                || picked
                    .iter()
                    .all(|a| q.options.iter().any(|o| o.label == *a)),
            "Use the exact option labels for: {}",
            q.question
        );
    }
    Ok(())
}

async fn propose(c: &Arc<Core>, parent: &str, a: Propose) -> R<Value> {
    let machine = Machine::find(c, &a.machine)?;
    let target = |sid: String| {
        let machine = machine.clone();
        async move {
            anyhow::ensure!(
                machine.key.is_some() || !is_orchestrator(c, &sid),
                "An orchestrator cannot act on an orchestrator's chat"
            );
            machine.session(c, &sid).await
        }
    };
    let text = |t: String| {
        let t = t.trim().to_owned();
        anyhow::ensure!(
            !t.is_empty() && t.len() <= MAX_TEXT,
            "Write a message of at most 64 KiB"
        );
        Ok(t)
    };
    let action = match a.request {
        Request::Start {
            project,
            agent,
            model,
            prompt,
            worktree,
        } => {
            let prompt = text(prompt)?;
            let projects: Vec<Project> = machine
                .call(c, "projects.list", json!({}), READ_TIMEOUT)
                .await?;
            let mut hits = projects
                .into_iter()
                .filter(|p| p.id == project || p.name.eq_ignore_ascii_case(&project));
            let found = hits.next().ok_or_else(|| {
                anyhow::anyhow!("No project named {project} on {}", machine.name)
            })?;
            anyhow::ensure!(
                hits.next().is_none(),
                "Several projects are named {project} on {}",
                machine.name
            );
            let agents: Vec<AgentDef> = machine
                .call(c, "agents.list", json!({}), READ_TIMEOUT)
                .await?;
            anyhow::ensure!(
                agents
                    .iter()
                    .any(|x| x.name == agent && x.chat.is_some() && x.installed != Some(false)),
                "{agent} cannot chat on {}",
                machine.name
            );
            Action::Start {
                project: found,
                agent,
                model: model.unwrap_or_default(),
                prompt,
                worktree: worktree.unwrap_or(true),
            }
        }
        Request::Send { session, text: t } => Action::Send {
            text: text(t)?,
            session: target(session).await?,
        },
        Request::Stop { session } => Action::Stop {
            session: target(session).await?,
        },
        Request::Approve {
            session,
            approval,
            decision,
        } => {
            anyhow::ensure!(
                decision != ApprovalDecision::Always,
                "Only allow or deny once here. Standing permission is given in the chat itself."
            );
            let session = target(session).await?;
            let approval = machine.approval(c, &session.id, &approval).await?;
            anyhow::ensure!(
                approval.questions.is_empty() || decision == ApprovalDecision::Deny,
                "The session asks a question. Use session_answer."
            );
            Action::Approve {
                session,
                approval,
                decision,
            }
        }
        Request::Answer {
            session,
            approval,
            answers,
        } => {
            let session = target(session).await?;
            let approval = machine.approval(c, &session.id, &approval).await?;
            check_answers(&approval, &answers)?;
            Action::Answer {
                session,
                approval,
                answers,
            }
        }
    };
    let will = describe(&machine.name, &action);
    let key = c.orchestrator.prepare(parent, machine, action);
    Ok(json!({
        "action": key,
        "will": will,
        "next": "Nothing has happened yet. Tell the user, ask for a yes and end your turn. Call action_confirm after they agree.",
    }))
}

fn describe(machine: &str, action: &Action) -> Value {
    match action {
        Action::Start {
            project,
            agent,
            model,
            prompt,
            worktree,
        } => json!({"start": agent, "model": model, "machine": machine, "project": project.name,
            "where": if *worktree { "a new worktree" } else { "the project's normal checkout" },
            "prompt": prompt}),
        Action::Send { session, text } => {
            json!({"sendTo": session.title, "machine": machine, "text": text})
        }
        Action::Stop { session } => json!({"stop": session.title, "machine": machine}),
        Action::Approve {
            session,
            approval,
            decision,
        } => json!({"decision": decision, "session": session.title, "machine": machine,
            "title": approval.title, "detail": approval.detail}),
        Action::Answer {
            session,
            approval,
            answers,
        } => json!({"answer": session.title, "machine": machine,
            "questions": approval.questions, "answers": answers}),
    }
}

async fn confirm(c: &Arc<Core>, parent: &str, action: &str) -> R<Value> {
    let (machine, action) = c.orchestrator.claim(parent, action)?;
    let uncertain = |e: anyhow::Error| {
        anyhow::anyhow!("{e}. The outcome is uncertain. Read the session before trying again.")
    };
    let unchanged = |sid: String, before: ChatApproval| {
        let machine = &machine;
        async move {
            anyhow::ensure!(
                machine.approval(c, &sid, &before.id).await? == before,
                "What the session waits for has changed. Prepare it again."
            );
            Ok(before.id)
        }
    };
    match action {
        Action::Start {
            project,
            agent,
            model,
            prompt,
            worktree,
        } => {
            let s: Session = machine
                .call(
                    c,
                    "compose.start",
                    json!({"projectId": project.id, "agent": agent, "model": model, "prompt": prompt,
                        "view": "chat", "access": "ask", "worktree": worktree}),
                    START_TIMEOUT,
                )
                .await
                .map_err(uncertain)?;
            Ok(json!({"started": s.id, "title": s.title, "machine": machine.name, "branch": s.branch}))
        }
        Action::Send { session, text } => {
            let chat = machine.chat(c, &session.id).await?;
            anyhow::ensure!(
                chat.approvals.is_empty(),
                "The session waits for an approval or answer. Handle that first."
            );
            anyhow::ensure!(
                !chat.busy,
                "The session is working. Wait until it is done, or stop it first."
            );
            machine
                .call::<Value>(
                    c,
                    "chat.send",
                    json!({"id": session.id, "text": text}),
                    READ_TIMEOUT,
                )
                .await
                .map_err(uncertain)?;
            Ok(json!({"sent": title_from(&text, 80), "session": session.id}))
        }
        Action::Stop { session } => {
            machine
                .call::<Value>(
                    c,
                    "chat.interrupt",
                    json!({"id": session.id}),
                    READ_TIMEOUT,
                )
                .await
                .map_err(uncertain)?;
            Ok(json!({"asked to stop": session.title}))
        }
        Action::Approve {
            session,
            approval,
            decision,
        } => {
            let approval = unchanged(session.id.clone(), approval).await?;
            machine
                .call::<Value>(
                    c,
                    "chat.approve",
                    json!({"id": session.id, "approval": approval, "decision": decision}),
                    READ_TIMEOUT,
                )
                .await
                .map_err(uncertain)?;
            Ok(json!({"decided": decision, "session": session.title}))
        }
        Action::Answer {
            session,
            approval,
            answers,
        } => {
            let approval = unchanged(session.id.clone(), approval).await?;
            machine
                .call::<Value>(
                    c,
                    "chat.answer",
                    json!({"id": session.id, "approval": approval, "answers": answers}),
                    READ_TIMEOUT,
                )
                .await
                .map_err(uncertain)?;
            Ok(json!({"answered": session.title}))
        }
    }
}

pub(crate) async fn handle(c: Arc<Core>, method: &str, params: Value) -> R<Value> {
    let parent = params["parent"].as_str().unwrap_or_default().to_owned();
    let allowed = is_orchestrator(&c, &parent);
    if method == "orchestrator.enabled" {
        return Ok(json!(allowed));
    }
    anyhow::ensure!(allowed, "Only an orchestrator bot can do this");
    match method {
        "orchestrator.overview" => Ok(overview(&c).await),
        "orchestrator.read" => read(&c, serde_json::from_value(params)?).await,
        "orchestrator.propose" => propose(&c, &parent, serde_json::from_value(params)?).await,
        "orchestrator.confirm" => {
            confirm(&c, &parent, params["action"].as_str().unwrap_or_default()).await
        }
        _ => anyhow::bail!("Unknown orchestrator method"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use saturn_base::protocol::{ChatOption, ChatQuestion};

    fn approval(q: ChatQuestion) -> ChatApproval {
        ChatApproval {
            id: "a".into(),
            title: "Asks".into(),
            detail: String::new(),
            questions: vec![q],
        }
    }

    #[test]
    fn answers_must_fit_the_question_and_secrets_are_refused() {
        let q = ChatQuestion {
            id: "q".into(),
            options: vec![ChatOption {
                label: "Red".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let pick = |a: &[&str]| -> ChatAnswers {
            [("q".to_string(), a.iter().map(|x| x.to_string()).collect())].into()
        };
        assert!(check_answers(&approval(q.clone()), &pick(&["Red"])).is_ok());
        assert!(check_answers(&approval(q.clone()), &pick(&["Green"])).is_err());
        assert!(check_answers(&approval(q.clone()), &pick(&["Red", "Red"])).is_err());
        assert!(check_answers(&approval(q.clone()), &ChatAnswers::new()).is_err());
        let secret = ChatQuestion { secret: true, ..q };
        assert!(check_answers(&approval(secret), &pick(&["Red"])).is_err());
    }

    #[test]
    fn cuts_on_a_character_boundary() {
        assert_eq!(cut("æøå", 3), "æøå");
        assert_eq!(cut("æøå", 2), "æø… [cut short]");
    }
}
