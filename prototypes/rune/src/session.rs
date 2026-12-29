//! Window-owned data. Route daemon events and RPC completions on the UI
//! thread, in receive order, including for the isolated in-memory session.
use super::*;

impl State {
    pub fn active(&self) -> Option<&Session> {
        let id = self.active.as_ref()?;
        self.sessions.iter().find(|row| &row.id == id)
    }

    pub fn machine(&self, id: &str) -> &str {
        self.owners.get(id).map(String::as_str).unwrap_or_default()
    }

    pub fn request(
        &mut self,
        machine: &str,
        method: &str,
        params: Value,
        done: impl FnOnce(&mut State, Reply, &mut Tx) + 'static,
    ) {
        self.sequence += 1;
        let id = self.sequence;
        self.pending.insert(id, Box::new(done));
        if let Some(memory) = &mut self.memory {
            let (reply, event) = memory.call(method, &params);
            self.replies.extend(event);
            self.replies.push_back(Response::Answer(id, reply));
        } else if !self.client.as_mut().is_some_and(|c| {
            c.send(
                machine,
                client::Request {
                    id,
                    method: method.into(),
                    params,
                },
            )
        }) {
            self.replies.push_back(Response::Answer(
                id,
                Err("The selected machine is offline.".into()),
            ));
        }
    }

    pub fn open_reply(&mut self, machine: &str, reply: Reply, tx: &mut Tx) {
        match reply.and_then(|v| serde_json::from_value::<Session>(v).map_err(|e| e.to_string())) {
            Ok(session) => {
                let id = session.id.clone();
                self.put_session(machine, session);
                self.open(&id, tx);
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn open(&mut self, id: &str, tx: &mut Tx) {
        if !self.sessions.iter().any(|s| s.id == id) {
            return;
        }
        self.page.clear();
        self.ui.home = false;
        self.ui.drawer_open = false;
        self.ui.menu = None;
        if view::focus_member(self,id,tx) || view::reveal_member(self,id,tx){return;}
        if self.active.as_deref() != Some(id) {
            let first=self.sample && self.active.is_none();
            view::record(self);
            self.active = Some(id.into());
            view::restore(self,first);
            self.reopen(tx);
        }
    }

    pub(super) fn reopen(&mut self, tx: &mut Tx) {
        commands::reset_navigation(self);
        settings::reapply(self);
        settings::packages::mcp::load(self);
        chat::open(self, tx);
        editor::open(self, tx);
        if self.ui.inspector {
            inspector::open(self, tx);
        }
        if self.ui.device && self.active.is_some() {
            device::open(self, tx);
        } else {
            device::close(self, tx);
        }
        view::restore_connections(self,tx);
    }

    pub fn home(&mut self, project: Option<String>, tx: &mut Tx) {
        self.ui.project = project.or_else(|| self.active().map(|x| x.project_id.clone()));
        self.ui.home = true;
        self.ui.drawer_open = false;
        self.ui.menu = None;
        self.page.clear();
        view::record(self);
        self.active = None;
        view::restore(self,false);
        self.reopen(tx);
    }

    fn reconcile(&mut self, tx: &mut Tx) {
        if self.ui.home || self.active().is_some() {
            return;
        }
        // Removing the machine that owns the active chat can switch the
        // underlying session while the user is still editing preferences.
        let settings_open = self.page == "settings";
        view::record(self);
        self.active = None;
        view::restore(self,false);
        if let Some(id) = self
            .sessions
            .iter()
            .filter(|s| s.parent_id.is_none() && s.view == saturn_base::protocol::SessionView::Chat)
            .max_by_key(|s| s.last_activity)
            .map(|s| s.id.clone())
        {
            self.open(&id, tx);
        } else {
            self.reopen(tx);
        }
        if settings_open {
            self.page = "settings".into();
        }
    }

    pub(crate) fn put_session(&mut self, machine: &str, row: Session) {
        let id = row.id.clone();
        let terminal = !row.archived && row.view == saturn_base::protocol::SessionView::Terminal
            && row.status == saturn_base::protocol::SessionStatus::Running;
        self.owners.insert(row.id.clone(), machine.to_owned());
        sidebar::observe(self,&row);
        if row.archived {
            sidebar::removed(self,&id);
            self.sessions.retain(|s| s.id != row.id);
            self.waiting.remove(&row.id);
        } else if let Some(entry) = self.sessions.iter_mut().find(|s| s.id == row.id) {
            *entry = row;
        } else {
            self.sessions.push(row);
        }
        environments::session_changed(self,machine,&id);
        if terminal {
            terminal::restarted(self,machine,&id);
        }
    }

    pub(crate) fn put_project(&mut self, machine: &str, row: Project) {
        if !machine.is_empty() && row.id == "wiki" {
            return;
        }
        self.owners.insert(row.id.clone(), machine.to_owned());
        if let Some(p) = self.projects.iter_mut().find(|p| p.id == row.id) {
            *p = row;
        } else {
            self.projects.push(row);
        }
    }

    fn status(&mut self, id: &str, row: &Value) {
        self.sidebar.status(id, row);
        if row["approvals"].as_array().is_some_and(|a| !a.is_empty()) {
            self.waiting.insert(id.into());
        } else {
            self.waiting.remove(id);
        }
    }

    pub(super) fn sync(&mut self, machine: &str) {
        chat::sync_limits(self,machine);
        if machine.is_empty() {
            settings::load(self);
            if let Some(revision) = self.client.as_ref().map(|c| c.revision) {
                self.request("", "machines.list", json!({}), move |s, result, tx| {
                    if let Ok(rows) = result && s.client.as_ref().is_some_and(|c| c.revision == revision) {
                        s.remotes(rows, tx);
                    }
                });
            }
        }
        for method in ["hello", "projects.list", "sessions.list", "chat.statuses"] {
            let key = machine.to_owned();
            self.request(machine, method, json!({}), move |s, reply, tx| {
                let v = match reply {
                    Ok(v) => v,
                    Err(error) => {
                        s.error = Some(format!("{method} · {error}"));
                        return;
                    }
                };
                let rows = || v.as_array().into_iter().flatten().cloned();
                match method {
                    "hello" => {
                        chat::capabilities(s,&key,&v);
                        if key.is_empty() {
                            settings::hello(s,&v);
                            commands::connect(s, &v);
                            settings::packages::connect(s, v["capabilities"]["packages"] == 1, v["capabilities"]["mcp.profiles"]==1);
                        }
                        if key.is_empty()
                            && let Some(name) = v["machine"].as_str()
                            && let Some(m) = s.machines.iter_mut().find(|m| m.key == key)
                        {
                            m.name = name.into();
                        }
                    }
                    "projects.list" => {
                        s.projects.retain(|p| s.owners.get(&p.id) != Some(&key));
                        for p in rows().filter_map(|v| serde_json::from_value(v).ok()) {
                            s.put_project(&key, p);
                        }
                    }
                    "sessions.list" => {
                        let previous = s
                            .active()
                            .filter(|row| s.machine(&row.id) == key)
                            .map(|row| row.view);
                        s.sessions.retain(|row| s.owners.get(&row.id) != Some(&key));
                        for row in rows().filter_map(|v| serde_json::from_value(v).ok()) {
                            s.put_session(&key, row);
                        }
                        let resumed = previous.zip(s.active().map(|row| row.view));
                        s.reconcile(tx);
                        if let Some((before, after)) = resumed {
                            if before != after {
                                s.reopen(tx);
                            } else {
                                chat::open(s, tx);
                                editor::open(s, tx);
                            }
                        }
                        s.prune_split(tx);
                        sidebar::refresh(s, tx);
                    }
                    "chat.statuses" => {
                        s.waiting.retain(|id| s.owners.get(id) != Some(&key));
                        s.sidebar.clear_status(&s.owners, &key);
                        for status in rows() {
                            if let Some(id) = status["sessionId"].as_str() {
                                s.status(id, &status);
                            }
                        }
                    }
                    _ => {}
                }
            });
        }
    }

    fn prune_split(&mut self, tx: &mut Tx) {
        view::reconcile_panes(self,tx);
    }

    pub(crate) fn remotes(&mut self, rows:Value, tx:&mut Tx) {
        let Ok(rows)=serde_json::from_value(rows) else {return;};
        let Some(client)=self.client.as_mut() else {return;};
        let removed=client.remotes(&mut self.machines,rows);
        for name in removed {
            view::drafts::detached(self,&name);
            self.sidebar.clear_status(&self.owners,&name);
            chat::invalidate(self,&name);
            terminal::link(self,&name,false,tx);
            self.projects.retain(|p|self.owners.get(&p.id)!=Some(&name));
            self.sessions.retain(|r|self.owners.get(&r.id)!=Some(&name));
            self.waiting.retain(|id|self.owners.get(id)!=Some(&name));
            self.owners.retain(|_,owner|owner!=&name);
            environments::detached(self,&name,tx);
        }
        self.reconcile(tx);
        self.prune_split(tx);
        sidebar::refresh(self,tx);
        environments::refresh(self);
    }

    fn event(&mut self, machine: &str, name: &str, data: Value, tx: &mut Tx) {
        // machines.changed carries credentials. Consume it before general event handlers.
        if name == "machines.changed" {
            if machine.is_empty(){self.remotes(data,tx);}
            return;
        }
        pages::event(self, machine, name, &data, tx);
        media::event(self, machine, name, &data, tx);
        design::event(self, machine, name, &data, tx);
        if name=="mcp.browser" && machine.is_empty() {browser::handoff(self,&data,tx);}
        environments::event(self, machine, name, &data, tx);
        terminal::event(self, machine, name, &data, tx);
        match name {
            "device.changed" => device::changed(self,machine,tx),
            "services.changed" => inspector::services_changed(self,machine,data),
            "usage.changed" => usage::changed(self,machine,data),
            "session.settled" => {
                if let Ok(result)=serde_json::from_value::<saturn_base::protocol::SessionSettled>(data) {
                    if let Some(error)=result.error {
                        self.error=Some(format!("Summary failed · {error}"));
                    } else if result.summarized {
                        self.notice=Some("Settle summary written".into());
                    }
                }
            }
            "session.changed" | "session.removed" => {
                inspector::tasks::changed(self);
                let old = self.active().map(|s| s.view);
                if name == "session.changed" {
                    if let Ok(row) = serde_json::from_value(data) {
                        self.put_session(machine, row);
                    }
                } else if let Some(id) = data["id"].as_str() {
                    sidebar::removed(self,id);
                    self.sessions.retain(|s| s.id != id);
                    self.waiting.remove(id);
                    chat::forget_limit(self,machine,id);
                    environments::session_changed(self,machine,id);
                }
                if let Some(current) = self.active()
                    && old != Some(current.view)
                {
                    self.reopen(tx);
                }
                self.prune_split(tx);
                self.reconcile(tx);
                sidebar::refresh(self, tx);
            }
            "app.changed" if machine.is_empty() => settings::apply(self, &data),
            "plugins.changed" if machine.is_empty() => settings::plugins::changed(self, data),
            "packages.changed" | "storage.changed" | "workflows.changed" | "workflows.runChanged" | "mcp.changed" if machine.is_empty() => settings::packages::event(self,name,&data),
            "test.changed" if data["sessionId"].as_str().is_some_and(|id|self.active.as_deref()==Some(id) && self.machine(id)==machine)=>view::components::refresh(self,tx,true),
            "keys.changed" if machine.is_empty() => commands::keys(self, data),
            "rune.changed" if machine.is_empty() => commands::refresh(self, false),
            "project.changed" => {
                if let Ok(row) = serde_json::from_value(data) {
                    self.put_project(machine, row);
                }
            }
            "project.removed" => {
                if let Some(id) = data["id"].as_str() {
                    self.projects.retain(|p| p.id != id);
                }
            }
            "chat.status" | "chat.reset" => {
                if let Some(id) = data["sessionId"].as_str() {
                    self.status(id, &data);
                }
                chat::event(self, machine, name, &data, tx);
            }
            _ => chat::event(self, machine, name, &data, tx),
        }
    }

    pub(super) fn drain(&mut self, tx: &mut Tx) -> bool {
        // Yield after a burst. Preserve queue order without starving keyboard/paint.
        for n in 0..256 {
            let response = self
                .replies
                .pop_front()
                .or_else(|| self.client.as_mut()?.next_response());
            match response {
                Some(Response::Link(key, online, problem)) => {
                    if let Some(m) = self.machines.iter_mut().find(|m| m.key == key) {
                        m.online = online;
                    }
                    environments::connection(self,&key,online);
                    if !online { chat::invalidate(self,&key); }
                    terminal::link(self, &key, online, tx);
                    if online {
                        self.sync(&key);
                    } else if key.is_empty() {
                        self.commands.disconnect();
                        settings::reapply(self);
        settings::packages::mcp::load(self);
                        settings::plugins::disconnect(self);
                    }
                    if key.is_empty() || problem.is_some() {
                        self.error = problem;
                    }
                }
                Some(Response::Answer(id, result)) => {
                    if let Some(done) = self.pending.remove(&id) {
                        done(self, result, tx);
                    }
                }
                Some(Response::Event(key, name, data)) => self.event(&key, name, data, tx),
                None => return n > 0,
            }
        }
        tx.request_poll();
        true
    }
}
