//! Treat the selected daemon's catalog as data. A mobile client never loads
//! provider packages, executes an agent command or collects credentials.
use super::*;
use serde_json::Value;

#[derive(Clone, Copy)]
pub struct Agent<'a> {
    pub id: &'a str,
    row: &'a Value,
}

pub fn catalog(machine: &MachineState) -> impl Iterator<Item = Agent<'_>> {
    machine.agents.iter().filter_map(|row| {
        let id = row["name"].as_str().filter(|v| !v.is_empty())?;
        let _driver = row["chat"].as_str().filter(|v| !v.is_empty())?;
        Some(Agent { id, row })
    })
}

pub fn find<'a>(machine: &'a MachineState, id: &str) -> Option<Agent<'a>> {
    catalog(machine).find(|a| a.id == id)
}

impl<'a> Agent<'a> {
    pub fn provider(self) -> bool {
        self.row["chat"] == "provider" || self.row["provider"].is_object()
    }
    pub fn label(self) -> &'a str {
        self.row["provider"]["label"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(self.id)
    }
    pub fn message(self) -> Option<&'a str> {
        self.row["provider"]["message"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
    }
    pub fn available(self) -> bool {
        self.row["installed"] != false
            && (!self.provider()
                || self.row["provider"].is_object()
                    && (self.message().is_none() || self.models().next().is_some()))
    }
    pub fn has(self, key: &str) -> bool {
        self.row["provider"]["capabilities"]
            .as_array()
            .is_some_and(|caps| caps.iter().any(|v| v == key))
    }
    pub fn access(self, kind: &str) -> bool {
        match kind {
            "" | "ask" => true,
            "auto" | "full" if self.provider() => self.has(kind),
            "auto" => self.row["chat"] != "acp",
            "full" => true,
            "readonly" => {
                !self.provider()
                    && matches!(self.row["chat"].as_str(), Some("codex" | "pi" | "claude"))
            }
            _ => false,
        }
    }
    pub fn models(self) -> impl Iterator<Item = &'a str> {
        self.row["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 1024)
            .take(512)
    }
    pub fn title(self, id: &str) -> String {
        self.row["provider"]["labels"]
            .get(id)
            .and_then(Value::as_str)
            .filter(|label| !label.is_empty() && *label != id)
            .map_or_else(|| id.to_owned(), |name| format!("{name} · {id}"))
    }
    pub fn levels(self, model: &str) -> impl Iterator<Item = &'a str> {
        let allowed = !self.provider() || self.has("effort");
        self.row["efforts"]
            .get(model)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(move |s| {
                allowed
                    && matches!(
                        *s,
                        "low" | "medium" | "high" | "xhigh" | "max" | "ultra" | "persistent"
                    )
            })
            .take(32)
    }
    pub fn model_available(self, id: &str) -> bool {
        id.is_empty()
            || !self.provider()
            || !self.has("models")
            || self.models().any(|model| model == id)
    }
    pub fn initial_model(self, preferred: &str) -> String {
        if self.provider() && preferred.is_empty() {
            return self.models().next().unwrap_or_default().into();
        }
        preferred.to_owned()
    }
}

impl State {
    pub fn selected_agent(&self) -> Option<Agent<'_>> {
        find(self.current()?, &self.new.agent)
    }
    pub fn agent_for_chat(&self, target: &Target) -> Option<Agent<'_>> {
        let machine = self.current()?;
        if target.machine != machine.machine {
            return None;
        }
        let id = machine.sessions.get(&target.session)?.agent.as_deref()?;
        find(machine, id)
    }
    pub fn choose_agent(&mut self, id: &str) {
        if self.new.agent == id || self.new.busy {
            return;
        }
        let Some(agent) = self
            .current()
            .and_then(|m| find(m, id))
            .filter(|agent| agent.available())
        else {
            return;
        };
        let model = agent.initial_model("");
        self.new.agent = id.to_owned();
        self.new.access.clear();
        self.choose_model(&model);
    }
    pub fn choose_model(&mut self, id: &str) {
        self.new.model = TextEdit::new(id);
        self.new.filter = TextEdit::new("");
        self.new.effort = None;
        self.new.browse = false;
    }
    pub fn effort(&self) -> Option<&str> {
        let (previous, level) = self.new.effort.as_ref()?;
        let model = self.new.model.text.trim();
        if previous != model {
            return None;
        }
        self.selected_agent()?
            .levels(model)
            .find(|candidate| *candidate == level)
    }
    pub fn check_access(&self) -> Result<(), &'static str> {
        let agent = self
            .selected_agent()
            .filter(|a| a.available())
            .ok_or("Choose a chat agent available on this machine.")?;
        if !agent.model_available(self.new.model.text.trim()) {
            return Err(
                "This provider no longer offers the selected model. Choose another or refresh the catalog.",
            );
        }
        if !agent.access(&self.new.access) {
            return Err("Choose an access mode supported by this agent.");
        }
        Ok(())
    }
}

impl State {
    pub fn refreshing_agents(&self) -> bool {
        self.agent_refresh
            .as_ref()
            .is_some_and(|(m, _)| Some(m) == self.machine.as_ref())
    }

    pub fn refresh_agents(&mut self) {
        if self.refreshing_agents() {
            return;
        }
        let Some(machine) = self.machine.clone() else {
            return;
        };
        let (Some(client), Some(jobs)) = (self.owner(&machine), &self.jobs) else {
            return;
        };
        let stamp = uuid::Uuid::new_v4();
        self.agent_refresh = Some((machine.clone(), stamp));
        let route = machine.clone();
        jobs.run(
            async move { client.refresh_agents(&route).await },
            move |s, result| {
                if s.agent_refresh.as_ref().is_none_or(|(_, id)| *id != stamp) {
                    return;
                }
                s.agent_refresh = None;
                if s.machine.as_ref() != Some(&machine) {
                    return;
                }
                s.refresh();
                if let Err(error) = result {
                    s.report(error);
                } else if s.page == Page::New && s.check_access().is_err() {
                    s.new.access.clear();
                    s.new.effort = None;
                }
            },
        );
    }
}
