//! Scope session and project identities to their daemon for this window's
//! lifetime. A copy of a Saturn database can legitimately reuse every ID.
//! Scope only protocol references. Tool IDs, file paths, image IDs, message
//! IDs, arbitrary text and nested hub calls stay opaque.
use serde_json::Value;

#[derive(Clone, Copy)]
pub(super) struct Scope(pub usize);

impl Scope {
    fn qualify(self, row: &mut Value, field: &str) {
        if let Some(Value::String(id)) = row.get_mut(field) {
            *id = format!("@{}:{id}", self.0);
        }
    }

    fn session(self, v: &mut Value) {
        for field in ["id", "projectId", "parentId"] {
            self.qualify(v, field);
        }
    }

    fn bot(self, bot: &mut Value) {
        if bot["projectId"] != "" {
            self.qualify(bot, "projectId");
        }
        for thread in bot
            .get_mut("threads")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Value::String(id) = thread {
                *id = format!("@{}:{id}", self.0);
            }
        }
    }

    pub fn reply(self, method: &str, v: &mut Value) {
        if self.0 == 0 {
            return;
        }
        match method {
            "bots.list" => {
                for bot in v.as_array_mut().into_iter().flatten() {
                    self.bot(bot);
                }
            }
            "bots.save" => self.bot(v),
            "bots.run" | "wiki.maintain" => self.session(v),
            "worktrees.list" | "worktrees.set" => {
                for rows in ["/list", "/review/list"] {
                    if let Some(rows) = v.pointer_mut(rows).and_then(Value::as_array_mut) {
                        for row in rows {
                            self.qualify(row, "projectId");
                        }
                    }
                }
            }
            "projects.list" => {
                if let Some(rows) = v.as_array_mut() {
                    // The built-in wiki in the main sidebar belongs to the primary daemon.
                    rows.retain(|p| p["id"] != "wiki");
                    for project in rows {
                        self.qualify(project, "id");
                    }
                }
            }
            "chat.rewindFiles" => {
                if let Some(row) = v.get_mut("session") {
                    self.session(row)
                }
            }
            "chat.limited" => {
                for row in v.as_array_mut().into_iter().flatten() {
                    if let Value::String(id) = row {
                        *id = format!("@{}:{id}", self.0);
                    }
                }
            }
            "sessions.list" | "sessions.search" | "chat.statuses" | "usage.spend" => {
                for row in v.as_array_mut().into_iter().flatten() {
                    match method {
                        "sessions.search" => {
                            if let Some(session) = row.get_mut("session") {
                                self.session(session);
                            }
                        }
                        "chat.statuses" | "usage.spend" => self.qualify(row, "sessionId"),
                        _ => self.session(row),
                    }
                }
            }
            "projects.add" | "projects.create" | "projects.clone" | "projects.update" => {
                self.qualify(v, "id")
            }
            "sessions.create" | "sessions.shellHere" | "sessions.archive" | "sessions.restart"
            | "sessions.rename" | "sessions.view" | "compose.start" | "compose.plan"
            | "chat.branch" | "chat.switch" | "chat.access" | "chat.effort" | "services.shell"
            | "commands.run" => self.session(v),
            "tasks.list" => {
                for task in v.as_array_mut().into_iter().flatten() {
                    self.qualify(task, "id");
                }
            }
            "tasks.get" | "tasks.stop" | "tasks.send" => self.qualify(v, "id"),
            "chat.get" | "services.get" | "services.action" => self.qualify(v, "sessionId"),
            _ => {}
        }
    }

    pub fn event(self, event: &str, v: &mut Value) {
        if self.0 == 0 {
            return;
        }
        match event {
            "session.changed" => self.session(v),
            "session.removed" | "session.settled" | "project.changed" | "project.removed"
            | "pty.data" | "pty.exit" => self.qualify(v, "id"),
            "services.changed" | "test.changed" => self.qualify(v, "sessionId"),
            "snapshots.changed" => self.qualify(v, "session"),
            name if name.starts_with("chat.") => self.qualify(v, "sessionId"),
            _ => {}
        }
    }

    pub fn request(self, method: &str, params: &mut Value) -> Result<(), String> {
        if method == "worktrees.clean"
            && let Some(rows) = params
                .pointer_mut("/review/list")
                .and_then(Value::as_array_mut)
        {
            for row in rows {
                self.unqualify(method, row, "projectId")?;
            }
        }
        let object_id = method.starts_with("chat.")
            || method.starts_with("sessions.")
            || method.starts_with("projects.")
            || matches!(
                method,
                "tasks.get" | "tasks.stop" | "tasks.send" | "workspace.transfer" | "images.file"
            )
            || method.starts_with("pty.");
        for field in [
            "sessionId",
            "projectId",
            "parentId",
            "id",
            "session",
            "parent",
            "project",
        ] {
            if field == "projectId"
                && method == "bots.save"
                && params["orchestrator"] == true
                && params[field] == ""
            {
                continue;
            }
            if field == "project" && method != "workspace.transfer" {
                continue;
            }
            if field == "parent" && !matches!(method, "tasks.list" | "tasks.start") {
                continue;
            }
            if field == "session" && !method.starts_with("snapshots.") {
                continue;
            }
            if field == "id" && !object_id {
                continue;
            }
            self.unqualify(method, params, field)?;
        }
        Ok(())
    }

    fn unqualify(self, method: &str, params: &mut Value, field: &str) -> Result<(), String> {
        let local = self.0 == 0;
        let Some(Value::String(id)) = params.get_mut(field) else {
            return Ok(());
        };
        if local && !id.starts_with('@') {
            return Ok(());
        }
        let mismatch = || format!("Cannot route {method} to a different machine.");
        if local {
            return Err(mismatch());
        }
        let raw = id
            .strip_prefix(&format!("@{}:", self.0))
            .ok_or_else(mismatch)?;
        *id = raw.to_owned();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plan_and_limits_names_are_unique_across_daemons() {
        let scope = Scope(4);
        let mut params = json!({"projectId":"@4:project","prompt":"@4:opaque"});
        scope.request("compose.plan", &mut params).unwrap();
        assert_eq!(params, json!({"projectId":"project","prompt":"@4:opaque"}));
        let mut created = json!({"id":"thread","projectId":"project"});
        scope.reply("compose.plan", &mut created);
        assert_eq!(created, json!({"id":"@4:thread","projectId":"@4:project"}));
        let mut spend = json!([{"sessionId":"thread","model":"thread"},{"sessionId":null}]);
        scope.reply("usage.spend", &mut spend);
        assert_eq!(
            spend,
            json!([{"sessionId":"@4:thread","model":"thread"},{"sessionId":null}])
        );
        let mut limits = json!(["thread", "other"]);
        scope.reply("chat.limited", &mut limits);
        let mut event = json!({"sessionId":"thread","limited":false});
        scope.event("chat.limited", &mut event);
        assert_eq!(limits, json!(["@4:thread", "@4:other"]));
        assert_eq!(event["sessionId"], limits[0]);
        let mut save = json!({"id":"@4:thread","text":"@4:thread"});
        scope.request("chat.savePlan", &mut save).unwrap();
        assert_eq!(save, json!({"id":"thread","text":"@4:thread"}));
    }

    #[test]
    fn bot_profiles_are_host_local_but_projects_and_threads_must_be_scoped() {
        let scope = Scope(4);
        let mut rows = json!([{"id":"bot","projectId":"project","threads":["x","y"],"wikiPage":"x"}, {"id":"orchestrator","orchestrator":true,"projectId":""}]);
        scope.reply("bots.list", &mut rows);
        assert_eq!(
            rows[0],
            json!({"id":"bot","projectId":"@4:project","threads":["@4:x","@4:y"],"wikiPage":"x"})
        );
        assert_eq!(rows[1]["projectId"], "");
        let mut request = json!({"id":rows[0]["id"],"projectId":rows[0]["projectId"]});
        assert!(Scope(3).request("bots.save", &mut request).is_err());
        assert!(Scope(0).request("bots.save", &mut request).is_err());
        scope.request("bots.save", &mut request).unwrap();
        assert_eq!(request, json!({"id":"bot","projectId":"project"}));
        scope.request("bots.save", &mut rows[1]).unwrap();
        rows[1]["orchestrator"] = false.into();
        assert!(scope.request("bots.save", &mut rows[1]).is_err());
        let mut response = json!({"id":"x","projectId":"project"});
        scope.reply("bots.run", &mut response);
        assert_eq!(response["id"], rows[0]["threads"][0]);
        assert_eq!(response["projectId"], rows[0]["projectId"]);
    }

    #[test]
    fn worktree_consent_and_activity_follow_only_the_selected_machine() {
        let scope = Scope(5);
        let original = json!({"list":[{"projectId":"p","path":"@3:untouched"}],"review":{"list":[{"projectId":"p","branch":"@3:also-opaque"}]}});
        for method in ["worktrees.list", "worktrees.set"] {
            let mut rows = original.clone();
            scope.reply(method, &mut rows);
            assert_eq!(rows["list"][0]["projectId"], "@5:p");
            let mut params = json!({"review":rows["review"]});
            assert!(Scope(0).request("worktrees.clean", &mut params).is_err());
            assert!(Scope(3).request("worktrees.clean", &mut params).is_err());
            scope.request("worktrees.clean", &mut params).unwrap();
            assert_eq!(params["review"], original["review"]);
            assert_eq!(rows["list"][0]["path"], "@3:untouched");
        }
        for (event, field) in [
            ("session.settled", "id"),
            ("services.changed", "sessionId"),
            ("test.changed", "sessionId"),
        ] {
            let mut v = json!({(field):"chat","detail":"chat"});
            scope.event(event, &mut v);
            assert_eq!(v, json!({(field):"@5:chat","detail":"chat"}));
        }
        for name in ["device.changed", "usage.changed"] {
            let mut v = json!({"id":"opaque"});
            scope.event(name, &mut v);
            assert_eq!(v, json!({"id":"opaque"}));
        }
    }

    #[test]
    fn git_transfer_targets_only_the_selected_machine_and_keeps_tokens_opaque() {
        let mut have = json!({"op":"have","project":"@3:project","repo":"@3:repo","branch":"dev"});
        assert!(Scope(0).request("workspace.transfer", &mut have).is_err());
        assert!(Scope(1).request("workspace.transfer", &mut have).is_err());
        Scope(3).request("workspace.transfer", &mut have).unwrap();
        assert_eq!(have["project"], "project");
        assert_eq!(have["repo"], "@3:repo");
        let mut prepare = json!({"op":"prepare","id":"@4:chat","token":"@4:opaque"});
        Scope(4)
            .request("workspace.transfer", &mut prepare)
            .unwrap();
        assert_eq!(
            prepare,
            json!({"op":"prepare","id":"chat","token":"@4:opaque"})
        );
    }

    #[test]
    fn duplicated_databases_have_distinct_views_and_original_wire_ids() {
        let mut rows =
            json!([{"id":"chat", "projectId":"project", "parentId":"parent", "title":"chat"}]);
        let original = rows.clone();
        Scope(0).reply("sessions.list", &mut rows);
        assert_eq!(rows, original);
        Scope(1).reply("sessions.list", &mut rows);
        assert_eq!(
            rows[0],
            json!({"id":"@1:chat","projectId":"@1:project","parentId":"@1:parent","title":"chat"})
        );
        for scope in [Scope(0), Scope(2)] {
            assert!(
                scope
                    .request("chat.get", &mut json!({"id":rows[0]["id"]}))
                    .is_err()
            );
        }
        Scope(1).request("sessions.create", &mut rows[0]).unwrap();
        assert_eq!(rows, original);
    }

    #[test]
    fn snapshot_references_cannot_be_routed_to_a_sibling_daemon() {
        let mut data = json!({"session":"owner","name":"@2:photo.png"});
        Scope(2).event("snapshots.changed", &mut data);
        assert_eq!(data["session"], "@2:owner");
        assert!(Scope(0).request("snapshots.read", &mut data).is_err());
        assert!(Scope(1).request("snapshots.write", &mut data).is_err());
        Scope(2).request("snapshots.send", &mut data).unwrap();
        assert_eq!(data, json!({"session":"owner","name":"@2:photo.png"}));
    }

    #[test]
    fn service_shells_and_task_ids_return_to_their_own_machine() {
        let scope = Scope(2);
        let mut shell = json!({"id":"shell","projectId":"project","parentId":"owner"});
        scope.reply("services.shell", &mut shell);
        assert_eq!(
            shell,
            json!({"id":"@2:shell","projectId":"@2:project","parentId":"@2:owner"})
        );
        let mut list = json!({"parent":"@2:owner"});
        assert!(Scope(1).request("tasks.list", &mut list).is_err());
        scope.request("tasks.list", &mut list).unwrap();
        assert_eq!(list, json!({"parent":"owner"}));
        let mut tasks = json!([{"id":"child","result":"@2:original"}]);
        scope.reply("tasks.list", &mut tasks);
        assert_eq!(tasks[0]["id"], "@2:child");
        assert!(Scope(0).request("tasks.stop", &mut tasks[0]).is_err());
        scope.request("tasks.stop", &mut tasks[0]).unwrap();
        assert_eq!(tasks[0], json!({"id":"child","result":"@2:original"}));
        let mut unrelated = json!({"parent":"do-not-rewrite"});
        scope.request("workers.list", &mut unrelated).unwrap();
        assert_eq!(unrelated["parent"], "do-not-rewrite");
    }

    #[test]
    fn chat_and_pty_events_use_the_same_keys_as_replies() {
        let scope = Scope(2);
        let mut data = json!({"sessionId":"session","item":{"id":"session","text":"session"}});
        let mut snapshot = data.clone();
        scope.event("chat.item", &mut data);
        scope.reply("chat.get", &mut snapshot);
        assert_eq!(snapshot, data);
        assert_eq!(data["sessionId"], "@2:session");
        assert_eq!(data["item"]["id"], "session");
        let mut pty = json!({"id":"session","data":"session"});
        scope.event("pty.data", &mut pty);
        assert_eq!(pty["id"], snapshot["sessionId"]);
        scope.request("pty.input", &mut pty).unwrap();
        assert_eq!(pty, json!({"id":"session","data":"session"}));
        let mut image = json!({"id":"image-id"});
        scope.request("images.get", &mut image).unwrap();
        assert_eq!(image["id"], "image-id");
        let mut file = json!({"id":"@2:session","path":"@2:opaque"});
        scope.request("images.file", &mut file).unwrap();
        assert_eq!(file, json!({"id":"session","path":"@2:opaque"}));
        let mut branch = json!({"restored":1,"session":{"id":"branch","projectId":"project"}});
        scope.reply("chat.rewindFiles", &mut branch);
        assert_eq!(
            branch,
            json!({"restored":1,"session":{"id":"@2:branch","projectId":"@2:project"}})
        );
    }
}
