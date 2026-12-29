use std::path::PathBuf;
use std::sync::{Arc, Weak};

use saturn_base::images::ImageStore;
use saturn_base::protocol::{Session, SessionStatus};
use saturn_chat::driver::AgentOpts;
use saturn_chat::hub::{ChatHub, HubHost};
use saturn_chat::log::ChatEvent;

use crate::core::Core;
use crate::util::now;

/// The hub reports to the clients and keeps the session row in step: busy shows as running, and the agent's own id is saved as the ref.
pub fn hub(core: Weak<Core>, images: ImageStore, saved: PathBuf) -> Arc<ChatHub> {
    let history = core.clone();
    let w = core.clone();
    let sink = Arc::new(move |ev: ChatEvent| {
        let Some(c) = w.upgrade() else { return };
        c.turns.observe(&c, &ev);
        if let ChatEvent::Item { session_id, item } = &ev {
            crate::resume::observe(&c, session_id, item);
        }
        match &ev {
            ChatEvent::Context {
                session_id,
                used,
                limit,
                reset,
            } => {
                let key = format!("context:{session_id}");
                let mut value = c
                    .store
                    .get(&key)
                    .and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok())
                    .unwrap_or_else(|| serde_json::json!({}));
                if *reset {
                    value["used"] = serde_json::Value::Null;
                }
                if let Some(n) = used {
                    value["used"] = (*n).into();
                }
                if let Some(n) = limit {
                    value["limit"] = (*n).into();
                }
                c.store.set(&key, &value.to_string());
            }
            ChatEvent::Ref { session_id, ref_ } => {
                let r = ref_.clone();
                c.patch(session_id, |s| s.ref_ = Some(r));
            }
            ChatEvent::Model { session_id, label } => {
                if c.store
                    .session(session_id)
                    .and_then(|s| s.model_label)
                    .as_deref()
                    != Some(label)
                {
                    let l = label.clone();
                    c.patch(session_id, |s| s.model_label = Some(l));
                }
            }
            ChatEvent::ProviderReady{session_id,provider,remote,model_id,model}=>{
                c.patch(session_id,|s|{
                    if s.driver!=Some(saturn_base::protocol::ChatDriver::Provider)
                        || s.agent.as_ref()!=Some(provider)
                        || s.ref_.as_ref().is_some_and(|r|Some(r)!=remote.as_ref())
                        || s.model.as_ref().is_some_and(|id|!id.is_empty() && model_id.as_ref().is_some_and(|m|m!=id)){
                        return;
                    }
                    s.ref_=remote.clone();
                    if let Some(alias)=model_id {s.model=Some(alias.clone());}
                    if let Some(label)=model {s.model_label=Some(label.clone());}
                });
            }
            ChatEvent::ProviderLimits{session_id,provider,windows,overage_enabled}=>{
                if let Some(s)=c.store.session(session_id)
                    && s.driver==Some(saturn_base::protocol::ChatDriver::Provider)
                    && s.agent.as_ref()==Some(provider) {
                        let label=c.agent_def(&s).and_then(|a|a.provider)
                            .map(|p|p.label).unwrap_or_else(||provider.clone());
                        c.provider_limits(provider,label,windows.clone(),*overage_enabled);
                }
            }
            ChatEvent::PlanLimits {
                provider,
                data,
                session_id,
            } => {
                let Some(session) = c.store.session(session_id) else {
                    return;
                };
                // A custom driver can be signed into a different account; one with a home has a plan of its own.
                let Some(agent) = session.agent.as_deref() else {
                    return;
                };
                let own =
                    *provider == "codex" && c.agent_def(&session).is_some_and(|a| a.home.is_some());
                if agent != *provider && !own {
                    return;
                }
                let windows = match *provider {
                    "claude" => saturn_forge::usage::claude_live_windows(data),
                    "codex" => saturn_forge::usage::codex_app_windows(data),
                    _ => return,
                };
                c.update_limits(agent, windows);
            }
            ChatEvent::Usage { session_id, used } => {
                let Some(s) = c.store.session(session_id) else {
                    return;
                };
                let agent = s
                    .agent
                    .clone()
                    .or_else(|| s.driver.map(|d| d.as_str().to_string()))
                    .unwrap_or_else(|| "agent".into());
                for u in used {
                    let model = u
                        .model
                        .clone()
                        .or_else(|| s.model.clone())
                        .unwrap_or_else(|| "default".into());
                    c.store.add_spend(now(), session_id, &agent, &model, u);
                }
            }
            ChatEvent::Status {
                session_id,
                busy,
                approvals,
                ..
            } => {
                if let Some((name, data)) = ev.wire() {
                    c.emitter().emit(name, &data);
                }
                c.push.status(session_id, *busy, approvals);
                let busy = *busy;
                c.patch(session_id, |s| {
                    s.status = if busy {
                        SessionStatus::Running
                    } else {
                        SessionStatus::Idle
                    };
                    s.last_activity = now();
                });
            }
            _ => {
                if let Some((name, data)) = ev.wire() {
                    c.emitter().emit(name, &data);
                }
            }
        }
    });
    // A bad command is reported before the hub is asked (see Core::send_chat), so here it only leaves the binary empty.
    let opts = Arc::new(move |s: &Session| -> AgentOpts {
        let Some(c) = core.upgrade() else {
            return AgentOpts::default();
        };
        let (bin, args) = c.chat_command(s).unwrap_or_default();
        let plan = c.store.get(&format!("planning:{}", s.id)).is_some();
        AgentOpts {
            provider: c.chat_provider(s).ok(),
            plan,
            suggestions: c.store.get(&format!("suggestions:{}", s.id)).is_some(),
            bin,
            args,
            label: Some(
                s.agent
                    .clone()
                    .or_else(|| s.driver.map(|d| d.as_str().to_string()))
                    .unwrap_or_else(|| "agent".into()),
            ),
            cwd: s.cwd.clone(),
            model: s.model.clone(),
            effort: s.effort,
            access: if plan {
                saturn_base::protocol::Access::Readonly
            } else {
                s.access
            },
            env: c.session_env(s, &Default::default()),
            mcp: if plan { None } else { c.mcp_for(s) },
        }
    });
    Arc::new(ChatHub::new(HubHost {
        emit: sink,
        handoff: Arc::new(move |sid| history.upgrade()?.store.handoff(sid)),
        opts,
        images,
        saved,
    }))
}
