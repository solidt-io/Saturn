//! Host-owned, typed operations available through the public package SDK.
//! The compatibility names accepted over RPC are registered by active packages.
use super::*;

mod wiki_setup;

#[derive(Deserialize)]
struct BoardList {
    project: Option<String>,
    session: Option<String>,
}

/// `session` is set when an agent calls through its MCP tools: it gives the home project, the task it was sent for,
/// and holds it back from marking anything done.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardGet {
    #[serde(rename = "ref")]
    ref_: Option<String>,
    session: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardCreate {
    #[serde(flatten)]
    properties: crate::board::Properties,
    project: Option<String>,
    session: Option<String>,
    title: String,
    body: Option<String>,
    status: Option<BoardStatus>,
    blocked_by: Option<Vec<String>>,
    #[serde(default)]
    subtasks: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardUpdate {
    #[serde(flatten)]
    properties: crate::board::Properties,
    #[serde(rename = "ref")]
    ref_: Option<String>,
    session: Option<String>,
    title: Option<String>,
    status: Option<BoardStatus>,
    body: Option<String>,
    blocked_by: Option<Vec<String>>,
    #[serde(default)]
    add_subtasks: Vec<String>,
    pr: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardSubtask {
    #[serde(rename = "ref")]
    ref_: String,
    index: usize,
    text: Option<String>,
    done: Option<bool>,
    #[serde(default)]
    remove: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardSend {
    #[serde(rename = "ref")]
    ref_: String,
    index: usize,
    agent: String,
    model: Option<String>,
    repo: Option<String>,
    branch: Option<String>,
    access: Option<Access>,
}

#[derive(Deserialize)]
struct BoardReview {
    session: String,
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardRef {
    #[serde(rename = "ref")]
    ref_: String,
}

#[derive(Deserialize)]
struct WikiPath {
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WikiWrite {
    path: String,
    text: String,
    #[serde(default)]
    updated_at: Option<i64>,
}

#[derive(Deserialize)]
struct SkillName {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WikiSetup {
    expected: Option<WikiStatus>,
    #[serde(default)]
    remove_remote: bool,
    #[serde(default, deserialize_with = "double_option")]
    maintainer_model: Option<Option<String>>,
    pr_auto: Option<bool>,
    path: String,
    #[serde(default, deserialize_with = "double_option")]
    remote: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    sync_at: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    maintainer_run: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    maintainer_at: Option<Option<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServicesAction {
    session_id: String,
    action: ServiceAction,
    service: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServicesLogs {
    session_id: String,
    service: String,
    since: Option<String>,
    tail: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServicesShell {
    session_id: String,
    service: String,
}

#[derive(Deserialize)]
struct ForgeOpen {
    forge: String,
    repo: String,
    number: u64,
    mode: String,
}

#[derive(Deserialize)]
struct ForgeRef {
    forge: String,
    repo: String,
    number: u64,
}

#[derive(Deserialize)]
struct ForgeClone {
    forge: String,
    repo: String,
    dir: Option<String>,
}

pub(crate) async fn invoke(c: &Core, method: &str, params: Value) -> R<Value> {
    match method {
        "board.list" => {
            let a: BoardList = p(params)?;
            let home = c.board_home(a.session.as_deref())?.map(|h| h.id);
            ok(c.board_list(a.project.as_deref().or(home.as_deref()))?)
        }
        "board.history" => {
            let a: BoardGet = p(params)?;
            let task = c.board_get(&a.ref_.unwrap_or_default(), None)?;
            ok(c.board_history(&task.ref_))
        }
        "board.get" => {
            let a: BoardGet = p(params)?;
            let home = c.board_home(a.session.as_deref())?;
            match (a.ref_.filter(|r| !r.trim().is_empty()), &a.session) {
                (Some(r), _) => ok(c.board_get(&r, home.as_ref())?),
                (None, Some(sid)) => match c.board_for_session(sid) {
                    Some((t, _)) => ok(t),
                    None => anyhow::bail!(
                        "this conversation was not sent a task from the board; name one"
                    ),
                },
                (None, None) => anyhow::bail!("which task?"),
            }
        }
        "board.create" => {
            let a: BoardCreate = p(params)?;
            let project = match (
                a.project.filter(|x| !x.trim().is_empty()),
                c.board_home(a.session.as_deref())?,
            ) {
                (Some(x), _) => c.find_project(&x)?,
                (None, Some(h)) => h,
                (None, None) => anyhow::bail!("which project?"),
            };
            ok(c.board_create(
                &project,
                &a.title,
                crate::board::Patch {
                    properties: a.properties,
                    status: a.status,
                    body: a.body,
                    blocked_by: a.blocked_by,
                    add_subtasks: a.subtasks,
                    ..Default::default()
                },
            )?)
        }
        "board.update" => {
            let a: BoardUpdate = p(params)?;
            let home = c.board_home(a.session.as_deref())?;
            let r = match (a.ref_.filter(|r| !r.trim().is_empty()), &a.session) {
                (Some(r), _) => r,
                (None, Some(sid)) => {
                    c.board_for_session(sid)
                        .map(|(t, _)| t.ref_)
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "this conversation was not sent a task from the board; name one"
                            )
                        })?
                }
                (None, None) => anyhow::bail!("which task?"),
            };
            ok(c.board_update(
                &r,
                home.as_ref(),
                crate::board::Patch {
                    properties: a.properties,
                    title: a.title,
                    status: a.status,
                    body: a.body,
                    blocked_by: a.blocked_by,
                    add_subtasks: a.add_subtasks,
                    pr: a.pr,
                },
                a.session.is_some(),
            )?)
        }
        "board.subtask" => {
            let a: BoardSubtask = p(params)?;
            ok(c.board_subtask(
                &a.ref_,
                a.index,
                crate::board::SubtaskEdit {
                    text: a.text,
                    done: a.done,
                    remove: a.remove,
                },
            )?)
        }
        "board.send" => {
            let a: BoardSend = p(params)?;
            let (task, session) = c.board_send(
                &a.ref_,
                a.index,
                crate::board::Send {
                    agent: a.agent,
                    model: a.model,
                    repo: a.repo,
                    branch: a.branch,
                    access: a.access,
                },
            )?;
            ok(json!({ "task": task, "session": session }))
        }
        "board.review" => {
            let a: BoardReview = p(params)?;
            ok(c.board_review(&a.session, a.note.as_deref().unwrap_or(""))?)
        }
        "board.remove" => {
            let a: BoardRef = p(params)?;
            c.board_remove(&a.ref_)?;
            Ok(Value::Null)
        }

        "board.docs" => {
            #[derive(Deserialize)]
            struct LocalDocs {
                project: String,
                request: saturn_hub::docs::Request,
            }
            let a: LocalDocs = p(params)?;
            ok(c.hub
                .lock()
                .unwrap()
                .documents(Some(&a.project), a.request, None)?)
        }
        "hub.issues" | "hub.docs" => {
            // Optional routing guard for desktop drafts and package actions.
            // Compare and capture the destination under the same lock. Never
            // forward this local expectation or our member key to a new Hub.
            let mut params = params;
            let expected = params.as_object_mut().and_then(|p| p.remove("expectedHub"));
            let (url, token) = {
                let mut hub = c.hub.lock().unwrap();
                let joined = hub.joined()?;
                if let Some(expected) = expected {
                    anyhow::ensure!(
                        expected == json!(joined.as_ref().map(|(url, _)| url)),
                        "Shared workspace changed. Reopen Tasks before continuing."
                    );
                }
                let Some(target) = joined else {
                    return if method == "hub.docs" {
                        ok(hub.documents(None, p(params)?, None)?)
                    } else {
                        ok(hub.board(p(params)?, None)?)
                    };
                };
                target
            };
            remote_hub(method, &url, &token, params).await
        }
        "wiki.status" => ok(c.wiki_status()),
        "wiki.setup" => {
            let a: WikiSetup = p(params)?;
            let abs = expand_home(&a.path);
            let _guard = wiki_setup::SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
            let remote = wiki_setup::prepare(&a, &abs, || c.wiki_status())?;
            update_config(&c.paths.config, |raw| {
                let h = home().to_string_lossy().into_owned();
                let shown = match abs.strip_prefix(&format!("{h}/")) {
                    Some(rest) => format!("~/{rest}"),
                    None => abs.clone(),
                };
                sub_table(raw, &["wiki"]).insert("path".into(), toml::Value::String(shown));
                if let Some(at) = a.sync_at {
                    set_or_remove(sub_table(raw, &["wiki", "sync"]), "at", at);
                }
                if a.maintainer_model.is_some()
                    || a.pr_auto.is_some()
                    || a.maintainer_run.is_some()
                    || a.maintainer_at.is_some()
                {
                    let m = sub_table(raw, &["wiki", "maintainer"]);
                    if let Some(model) = a.maintainer_model {
                        set_or_remove(m, "model", model);
                    } else if a
                        .maintainer_run
                        .as_ref()
                        .is_some_and(|run| !run.as_ref().is_some_and(|cmd| cmd.contains("{model}")))
                    {
                        m.remove("model");
                    }
                    if let Some(enabled) = a.pr_auto {
                        m.insert("pr_auto".into(), toml::Value::Boolean(enabled));
                    }
                    if let Some(run) = a.maintainer_run {
                        set_or_remove(m, "run", run);
                    }
                    if let Some(at) = a.maintainer_at {
                        set_or_remove(m, "at", at);
                    }
                }
            })?;
            if let Some(remote) = remote {
                remote.apply()?;
            }
            c.ensure_wiki_project(&abs);
            let st = c.wiki_status();
            c.emit("wiki.changed", &st);
            ok(st)
        }
        "wiki.sync" => {
            let Some(path) = c.config().wiki.path else {
                anyhow::bail!("set up the wiki first")
            };
            let at = chrono::Utc::now().format("%Y-%m-%dT%H:%M");
            c.run_sync(&path, &format!("wiki: sync {at}"));
            ok(c.wiki_status())
        }
        "wiki.maintain" => ok(c.maintain().await?),
        "wiki.pages" => ok(saturn_tools::wiki::pages(&wiki_root(c)?)),
        "wiki.read" => {
            let a: WikiPath = p(params)?;
            ok(saturn_tools::wiki::read_page(&wiki_root(c)?, &a.path)?)
        }
        "wiki.write" => {
            let a: WikiWrite = p(params)?;
            let f = saturn_tools::wiki::write_page(&wiki_root(c)?, &a.path, &a.text, a.updated_at)?;
            c.emit("wiki.pages", &json!({ "path": f.path }));
            ok(f)
        }
        "wiki.remove" => {
            let a: WikiPath = p(params)?;
            saturn_tools::wiki::remove_page(&wiki_root(c)?, &a.path)?;
            c.emit("wiki.pages", &json!({ "path": a.path }));
            ok(json!({}))
        }
        "wiki.guide" => ok(saturn_tools::wiki::guide(&wiki_root(c)?)),
        "wiki.skill" => {
            let a: SkillName = p(params)?;
            let root = wiki_root(c)?;
            let path = saturn_tools::wiki::skill_path(a.name.trim());
            let f = saturn_tools::wiki::read_page(&root, &path)?;
            if f.updated_at == 0 {
                anyhow::bail!("no skill named {:?} in the wiki", a.name);
            }
            ok(f)
        }

        "services.get" => {
            let a: SessionOnly = p(params)?;
            ok(c.services_get(&a.session_id).await?)
        }
        "services.action" => {
            let a: ServicesAction = p(params)?;
            ok(
                c.services_action(&a.session_id, a.action, a.service.as_deref())
                    .await?,
            )
        }
        "services.logs" => {
            let a: ServicesLogs = p(params)?;
            let lines = c
                .services_logs(
                    &a.session_id,
                    &a.service,
                    a.since.as_deref(),
                    a.tail.unwrap_or(500.0) as i64,
                )
                .await?;
            ok(json!({ "lines": lines }))
        }
        "services.shell" => {
            let a: ServicesShell = p(params)?;
            ok(c.services_shell(&a.session_id, &a.service)?)
        }

        "forge.get" => {
            let a: Refresh = p(params)?;
            ok(c.forge_get(a.refresh.unwrap_or(false)))
        }
        "forge.detail" | "forge.patch" | "forge.workspace" => {
            let a: ForgeRef = p(params)?;
            if method == "forge.workspace" {
                c.review_workspace(&a.forge, &a.repo, a.number).await
            } else {
                c.review_data(&a.forge, &a.repo, a.number, method == "forge.patch")
                    .await
            }
        }
        "forge.open" => {
            let a: ForgeOpen = p(params)?;
            ok(c.forge_open(&a.forge, &a.repo, a.number, &a.mode).await?)
        }
        "forge.reviewerCandidates" => {
            let a: ForgeRef = p(params)?;
            c.reviewer_candidates(&a.forge, &a.repo, a.number).await
        }
        "forge.setReviewers" => {
            #[derive(Deserialize)]
            struct Reviewers {
                #[serde(flatten)]
                item: ForgeRef,
                reviewers: Vec<crate::review::Reviewer>,
                requested: bool,
            }
            let a: Reviewers = p(params)?;
            c.set_reviewers(
                &a.item.forge,
                &a.item.repo,
                a.item.number,
                a.requested,
                a.reviewers,
            )
            .await?;
            ok(())
        }
        "forge.approve" => {
            let a: ForgeRef = p(params)?;
            c.forge_approve(&a.forge, &a.repo, a.number).await?;
            Ok(Value::Null)
        }
        "forge.clone" => {
            let a: ForgeClone = p(params)?;
            ok(c.forge_clone(&a.forge, &a.repo, a.dir.as_deref()).await?)
        }

        "bots.list" | "bots.save" | "bots.run" | "bots.delete" => bots::handle(c, method, params),
        "design.history" | "design.read" | "design.save" | "design.propose"
        | "design.proposals" | "design.preview" | "design.dismiss" => {
            crate::design::handle(c, params, method)
        }
        _ => anyhow::bail!("No such native action"),
    }
}
