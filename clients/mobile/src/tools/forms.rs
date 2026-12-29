use super::*;

fn csv(input: &str) -> Vec<&str> {
    let mut seen = BTreeSet::new();
    input
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty() && seen.insert(*v))
        .collect()
}

fn typed<'a>(row: &'a Value, key: &str, otherwise: &'a str) -> &'a str {
    row[key].as_str().unwrap_or(otherwise)
}

impl Form {
    fn new(kind: Kind, data: Value, project: &str, agent: &str, area: &str) -> Self {
        let mut form = Self {
            kind,
            original: Value::Null,
            fields: BTreeMap::new(),
            initial: BTreeMap::new(),
        };
        match kind {
            Kind::Task | Kind::Issue => {
                for field in ["title", "body"] {
                    form.set(field, text_field(&data, field));
                }
                form.set("labels", &names(&data["labels"]));
                if kind == Kind::Issue {
                    form.set("stage", typed(&data, "stage", "backlog"));
                    form.set("priority", typed(&data, "priority", "none"));
                    form.set("assignee", text_field(&data, "assignee"));
                    form.set("comment", "");
                } else {
                    form.set("status", typed(&data, "status", "backlog"));
                    form.set("priority", text_field(&data, "priority"));
                    form.set("project", typed(&data, "projectId", project));
                    form.set("workType", typed(&data, "workType", "task"));
                    form.set("module", typed(&data, "module", area));
                    form.set("due", text_field(&data, "due"));
                    form.set("blockedBy", &names(&data["blockedBy"]));
                    form.set("subtasks", "");
                }
            }
            Kind::Bot => {
                for field in ["name", "model", "instructions", "memory", "task"] {
                    form.set(field, text_field(&data, field));
                }
                form.set("project", typed(&data, "projectId", project));
                form.set("agent", typed(&data, "agent", agent));
                form.set(
                    "role",
                    if data["orchestrator"] == true || data.is_null() && project.is_empty() {
                        "orchestrator"
                    } else {
                        "bot"
                    },
                );
                form.set(
                    "schedule",
                    &data["intervalHours"]
                        .as_u64()
                        .unwrap_or_default()
                        .to_string(),
                );
            }
            Kind::Run => form.set("task", text_field(&data, "task")),
            Kind::Project => form.set("name", ""),
        }
        form.initial = form
            .fields
            .iter()
            .map(|(key, value)| (*key, value.text.clone()))
            .collect();
        form.original = data;
        form
    }

    fn task(&self) -> Value {
        let mut data = json!({"title":self.get("title").trim(),"body":self.get("body"),"priority":self.get("priority"),
            "status":self.get("status"),"labels":csv(self.get("labels")),"workType":self.get("workType"),
            "due":self.get("due").trim(),"module":self.get("module").trim(),"blockedBy":csv(self.get("blockedBy"))});
        let subtasks = self
            .get("subtasks")
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        if let Some(key) = self.original["ref"].as_str() {
            data["ref"] = json!(key);
            data["addSubtasks"] = json!(subtasks);
        } else {
            data["project"] = json!(self.get("project"));
            data["subtasks"] = json!(subtasks);
        }
        data
    }

    fn issue(&self) -> Value {
        json!({"title":self.get("title").trim(),"body":self.get("body"),"stage":self.get("stage"),
            "priority":self.get("priority"),"assignee":self.get("assignee"),"labels":csv(self.get("labels")),
            "id":self.original["id"].as_u64().unwrap_or(0),"version":self.original["version"].as_u64().unwrap_or(0),
            "parent":self.original["parent"]})
    }

    fn bot(&self) -> Value {
        let orchestrator = self.get("role") == "orchestrator";
        let mut bot = json!({"projectId":if orchestrator{""}else{self.get("project")},"orchestrator":orchestrator,
            "intervalHours":self.get("schedule").parse::<u32>().unwrap_or_default(),
            "name":self.get("name").trim(),"agent":self.get("agent"),"model":self.get("model").trim(),
            "instructions":self.get("instructions"),"memory":self.get("memory"),"task":self.get("task")});
        if let Some(id) = self.original["id"].as_str() {
            bot["id"] = json!(id);
        }
        if let Some(wiki) = self.original.get("wikiPage") {
            bot["wikiPage"] = wiki.clone();
        }
        bot
    }

    fn validate(&self) -> Option<&'static str> {
        let missing = |key| self.get(key).trim().is_empty();
        match self.kind {
            Kind::Issue | Kind::Task if missing("title") => Some("Enter a title."),
            Kind::Project | Kind::Bot if missing("name") => Some("Enter a name."),
            Kind::Task if missing("project") => Some("Choose a project first."),
            Kind::Run if missing("task") => Some("Describe what the bot should do."),
            Kind::Bot if missing("agent") => Some("Choose an installed chat agent."),
            Kind::Bot
                if self.get("role") != "orchestrator"
                    && (missing("project") || missing("instructions")) =>
            {
                Some("Choose a project and add instructions.")
            }
            Kind::Bot if self.get("schedule") != "0" && missing("task") => {
                Some("Scheduled runs need a default task.")
            }
            _ => None,
        }
    }
}

impl State {
    pub fn edit_form(&mut self, kind: Kind, data: Value) {
        if self.tools.mutating {
            return;
        }
        let Some(machine) = self.current() else {
            return;
        };
        let first = machine
            .projects
            .keys()
            .find(|k| !matches!(k.as_str(), "wiki" | "orchestrator"))
            .map_or("", String::as_str);
        let project = if self.tools.filter("project").is_empty() {
            first
        } else {
            self.tools.filter("project")
        };
        let agent = agents::catalog(machine)
            .find(|row| row.available())
            .map_or("", |row| row.id);
        let form = Form::new(kind, data, project, agent, self.tools.filter("area"));
        let thread = kind == Kind::Issue && form.original["id"].as_u64().is_some_and(|id| id > 0);
        self.tools.form = Some(form);
        self.tools.error = None;
        self.tools.job = None;
        self.tools.detail = Value::Null;
        self.tools.confirm = None;
        if thread {
            self.issue_thread(false);
        }
    }

    pub fn close_form(&mut self) {
        if !self.tools.mutating {
            self.tools.form = None;
            self.tools.job = None;
            self.tools.error = None;
            self.tools.confirm = None;
        }
    }

    fn saved_form(&mut self, _value: Value) {
        self.close_form();
        self.reload_tools(false);
        self.tools.message = Some("Saved.".into());
    }

    pub fn save_form(&mut self, confirmed: bool) {
        if self.tools.mutating {
            return;
        }
        let Some(form) = self.tools.form.as_ref() else {
            return;
        };
        if let Some(error) = form.validate() {
            self.tools.error = Some(error.into());
            return;
        }
        match form.kind {
            Kind::Task => {
                let data = form.task();
                let original = form.original.clone();
                self.route_job(
                    true,
                    move |w, m| async move {
                        let method = if let Some(key) = original["ref"].as_str() {
                            let fresh = w.request(&m, "board.get", json!({"ref":key})).await?;
                            if fresh["ref"] != original["ref"]
                                || fresh["updatedAt"] != original["updatedAt"]
                                || fresh["body"] != original["body"]
                            {
                                return Err(ClientError::Rejected(
                                    "The task changed. Reopen it before saving.".into(),
                                ));
                            }
                            "board.update"
                        } else {
                            "board.create"
                        };
                        w.request(&m, method, data).await
                    },
                    State::saved_form,
                );
            }
            Kind::Issue => {
                if !form.get("comment").trim().is_empty() {
                    self.tools.error =
                        Some("Send or clear your comment before saving the issue.".into());
                    return;
                }
                let params = json!({"action":"save","expectedHub":self.tools.current_hub,"issue":form.issue()});
                self.request_tool(true, "hub.issues", params, |s, board| {
                    s.close_form();
                    s.tools.data = board;
                    s.tools.message = Some("Issue saved.".into());
                });
            }
            Kind::Project => {
                let params = json!({"name":form.get("name").trim()});
                self.request_tool(true, "projects.create", params, |s, project| {
                    s.tools.change_filter("project", text_field(&project, "id"));
                    s.saved_form(project);
                });
            }
            Kind::Bot => {
                if !self
                    .current()
                    .and_then(|m| agents::find(m, form.get("agent")))
                    .is_some_and(|a| a.available() && a.model_available(form.get("model").trim()))
                {
                    self.tools.error =
                        Some("Choose an available chat agent and model on this machine.".into());
                    return;
                }
                if !confirmed && form.get("role") == "orchestrator" {
                    self.tools.confirm = Some(Confirm::SaveOrchestrator);
                    return;
                }
                self.request_tool(true, "bots.save", form.bot(), State::saved_form);
            }
            Kind::Run => {
                if !confirmed {
                    self.tools.confirm = Some(Confirm::Run);
                    return;
                }
                let params = json!({"id":form.original["id"],"task":form.get("task").trim()});
                self.request_tool(true, "bots.run", params, |s, result| {
                    s.close_form();
                    if let (Some(id), Some(machine)) = (result["id"].as_str(), s.machine.as_ref()) {
                        s.wanted = Some(machine.session(id));
                        s.refresh();
                    } else {
                        s.tools.error =
                            Some("The bot started without a chat id. Refresh the list.".into());
                    }
                });
            }
        }
    }

    pub(super) fn delete_bot(&mut self) {
        if let Some(form) = &self.tools.form
            && form.kind == Kind::Bot
            && let Some(id) = form.original["id"].as_str()
        {
            self.request_tool(true, "bots.delete", json!({"id":id}), State::saved_form);
        }
    }

    pub(super) fn fetch_issues(&mut self) {
        self.route_job(
            false,
            |w, m| async move {
                let settings = w.request(&m, "hub.settings", json!({})).await?;
                let origin = settings["joined"].clone();
                let board = w
                    .request(
                        &m,
                        "hub.issues",
                        json!({"action":"list","expectedHub":origin}),
                    )
                    .await?;
                Ok((origin, board))
            },
            |s, (origin, board)| {
                s.tools.current_hub = origin;
                s.tools.data = board;
            },
        );
    }

    pub fn issue_thread(&mut self, comment: bool) {
        let Some(form) = &self.tools.form else { return };
        let Some(id) = form.original["id"].as_u64().filter(|id| *id != 0) else {
            return;
        };
        let mut params = json!({"action":"thread","issue":id,"expectedHub":self.tools.current_hub});
        if comment {
            let body = form.get("comment").trim();
            if body.is_empty() {
                return;
            }
            params["action"] = json!("comment");
            params["body"] = json!(body);
        }
        self.request_tool(comment, "hub.issues", params, move |s, data| {
            if comment && let Some(form) = &mut s.tools.form {
                form.set("comment", "");
            }
            s.tools.detail = data;
        });
    }
}
