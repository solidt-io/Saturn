use std::collections::BTreeMap;
use std::time::Duration;

use saturn_base::argv::{fill_template, quote, vars};
use saturn_base::git::{current_branch, is_repo, slug, try_git};
use saturn_base::paths::{dirname, join, resolve};
use saturn_base::protocol::*;
use saturn_forge::forge::{self as fg, ForgejoApi};
use saturn_repo::repo_config::load_repo_config;
use saturn_repo::services::{self as sv, ComposeTarget, PORT_STEP};
use serde_json::{Value, json};

use crate::core::{Core, R, StartInput};
use crate::util::{exists, id, now};

pub struct Target {
    pub target: Option<ComposeTarget>,
    pub slot: u32,
    pub project: String,
    pub cwd: String,
    pub env: BTreeMap<String, String>,
}

impl Core {
    pub fn forge_get(&self, refresh: bool) -> ForgeState {
        let go = {
            let m = self.m();
            let stale = m.forge.fetched_at.is_none_or(|t| now() - t > 180_000);
            (refresh || stale) && !m.forge.loading
        };
        if go {
            self.mark_loading();
            let me = self.arc();
            tokio::spawn(async move { me.fetch_forge().await });
        }
        self.m().forge.clone()
    }

    /// Set before the reply goes out, so the caller already sees loading.
    fn mark_loading(&self) {
        let st = {
            let mut m = self.m();
            m.forge.loading = true;
            m.forge.clone()
        };
        self.emit("forge.changed", &st);
    }

    pub async fn refresh_forge(&self) {
        self.mark_loading();
        self.fetch_forge().await
    }

    async fn fetch_forge(&self) {
        let accounts = self.config().forge.accounts;
        let results = futures_util::future::join_all(accounts.into_iter().map(|a| async move {
            if a.kind == ForgeKind::Github {
                fg::fetch_github(&a).await
            } else {
                fg::fetch_forgejo(&a).await
            }
        }))
        .await;
        if self.is_closed() {
            return;
        }
        let items: Vec<ForgeItem> = results.iter().flat_map(|r| r.items.clone()).collect();
        let raw: Vec<fg::RawRepo> = results.iter().flat_map(|r| r.repos.clone()).collect();
        let repos = fg::merge_repos(&raw, &items, &self.local_repos(), |id| self.host_of(id));
        let state = ForgeState {
            accounts: results.into_iter().map(|r| r.account).collect(),
            repos,
            items,
            fetched_at: Some(now()),
            loading: false,
        };
        self.m().forge = state.clone();
        self.store.set(
            "forge.state",
            &serde_json::to_string(&state).unwrap_or_default(),
        );
        self.emit("forge.changed", &state);
    }

    pub async fn forge_open(
        &self,
        forge: &str,
        repo: &str,
        number: u64,
        mode: &str,
    ) -> R<ForgeOpened> {
        let it = self
            .m()
            .forge
            .items
            .iter()
            .find(|x| {
                x.forge == forge
                    && x.repo == repo
                    && x.number == number
                    && x.kind != ForgeItemKind::Issue
            })
            .cloned()
            .filter(|x| x.branch.is_some())
            .ok_or_else(|| {
                anyhow::anyhow!("#{number} is not in the Forge cache. Refresh Forge and try again.")
            })?;
        let it_branch = it.branch.clone().unwrap_or_default();
        let (project, local) = self.local_repo(forge, repo)?;
        let fetch = |what: String| {
            let path = local.path.clone();
            async move {
                fg::run(
                    "git",
                    &[
                        "-C".to_string(),
                        path,
                        "fetch".into(),
                        "-q".into(),
                        "origin".into(),
                        what,
                    ],
                )
                .await
            }
        };
        let branch = if it.fork {
            format!("pr/{number}")
        } else {
            it_branch.clone()
        };
        fetch(if it.fork {
            format!("refs/pull/{number}/head")
        } else {
            it_branch.clone()
        })
        .await?;
        let head = try_git(&local.path, &["rev-parse", "FETCH_HEAD"]);
        if let Some(h) = &head
            && it.fork
            && try_git(
                &local.path,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{branch}"),
                ],
            )
            .is_none()
        {
            fg::run("git", &["-C", &local.path, "branch", &branch, h]).await?;
        }
        if let Some(b) = &it.base {
            let _ = fetch(b.clone()).await;
        }
        let loc = self.resolve_cwd(&project, Some(&local.name), Some(&branch))?;
        let note = match &head {
            Some(h) => fg::fast_forward(&loc.cwd, h, &branch).await?,
            None => None,
        };
        let mut diff_file = None;
        if mode != "shell" {
            let base = it
                .base
                .as_ref()
                .map(|b| format!("origin/{b}"))
                .unwrap_or_else(|| "HEAD~1".into());
            let diff = fg::run("git", &["-C", &loc.cwd, "diff", &format!("{base}...HEAD")]).await?;
            let f = join(
                &self.paths.data.to_string_lossy(),
                &format!("diffs/{forge}-{}-{number}.diff", slug(repo)),
            );
            std::fs::create_dir_all(dirname(&f))?;
            std::fs::write(&f, diff)?;
            diff_file = Some(f);
        }
        let title = format!("#{number} {}", it.title);
        let cut = |s: String| s.chars().take(60).collect::<String>();
        let session = if mode == "diff" {
            let file = diff_file.clone().unwrap_or_default();
            let inner = fill_template(
                &self.config().editor,
                &vars(&[("file", Some(&file)), ("line", Some("1"))]),
            )?;
            self.start(
                &project,
                StartInput {
                    repo: Some(local.name.clone()),
                    kind: Some(SessionKind::Editor),
                    inner: Some(inner),
                    title: cut(format!("diff {title}")),
                    cwd: Some(loc.cwd.clone()),
                    ..Default::default()
                },
            )?
        } else {
            self.start(
                &project,
                StartInput {
                    repo: Some(local.name.clone()),
                    kind: Some(SessionKind::Shell),
                    title: cut(title),
                    cwd: Some(loc.cwd.clone()),
                    ..Default::default()
                },
            )?
        };
        Ok(ForgeOpened {
            session,
            project_id: project.id,
            branch,
            diff_file,
            note,
        })
    }

    pub async fn forge_approve(&self, forge: &str, repo: &str, number: u64) -> R<()> {
        let acc = self
            .config()
            .forge
            .accounts
            .into_iter()
            .find(|a| a.id == forge)
            .ok_or_else(|| anyhow::anyhow!("unknown forge {forge}"))?;
        if acc.kind == ForgeKind::Github {
            let r = if acc.host == "github.com" {
                repo.to_string()
            } else {
                format!("{}/{repo}", acc.host)
            };
            fg::run(
                "gh",
                &["pr", "review", &number.to_string(), "--approve", "-R", &r],
            )
            .await?;
        } else {
            ForgejoApi::new(&acc.url, fg::forge_token(&acc))
                .call::<Value>(
                    &format!("/repos/{repo}/pulls/{number}/reviews"),
                    "POST",
                    Some(&json!({ "event": "APPROVED", "body": "" })),
                )
                .await?;
        }
        let me = self.arc();
        tokio::spawn(async move { me.refresh_forge().await });
        Ok(())
    }

    pub async fn forge_clone(&self, forge: &str, repo: &str, dir: Option<&str>) -> R<Project> {
        let acc = self
            .config()
            .forge
            .accounts
            .into_iter()
            .find(|a| a.id == forge)
            .ok_or_else(|| anyhow::anyhow!("unknown forge {forge}"))?;
        let (cmd, args) = if acc.kind == ForgeKind::Github {
            let r = if acc.host == "github.com" {
                repo.to_string()
            } else {
                format!("{}/{repo}", acc.host)
            };
            ("gh".to_string(), vec!["repo".into(), "clone".into(), r])
        } else {
            let url = self
                .m()
                .forge
                .repos
                .iter()
                .find(|x| x.forge == forge && x.name == repo)
                .map(|r| r.clone_url.clone())
                .filter(|u| !u.is_empty())
                .unwrap_or_else(|| format!("{}/{repo}.git", acc.url));
            ("git".to_string(), vec!["clone".into(), url])
        };
        self.clone_into(&format!("{}/{repo}", self.host_of(forge)), dir, cmd, args)
            .await
    }

    /// Any git URL, or owner/name for GitHub. A GitHub repo goes through gh when a GitHub account is set up, so
    /// private repos clone with its login; anything else is a plain git clone, which uses your SSH keys and git's credentials.
    pub async fn project_clone(&self, url: &str, dir: Option<&str>) -> R<Project> {
        let u = url.trim();
        let short = regex::Regex::new(r"^[\w.-]+/[\w.-]+$")?
            .is_match(u)
            .then(|| format!("github.com/{}", u.strip_suffix(".git").unwrap_or(u)));
        let bad = || {
            anyhow::anyhow!(
                "\"{u}\" is not a git URL. Paste one like https://github.com/owner/repo or git@host:owner/repo.git"
            )
        };
        let mut path = short
            .clone()
            .or_else(|| fg::url_path(Some(u)))
            .ok_or_else(bad)?;
        let parts: Vec<String> = path.split('/').map(String::from).collect();
        if parts.len() < 3 {
            return Err(bad());
        }
        let host = parts[0].clone();
        // A link to a page inside a GitHub repo (…/tree/main/src) still means the repo.
        let page = host == "github.com" && parts.len() > 3;
        if page {
            path = format!("{host}/{}", parts[1..3].join("/"));
        }
        let name = path.split('/').skip(1).collect::<Vec<_>>().join("/");
        let gh = (host == "github.com")
            .then(|| {
                self.config()
                    .forge
                    .accounts
                    .into_iter()
                    .find(|a| a.kind == ForgeKind::Github && self.host_of(&a.id) == host)
            })
            .flatten();
        if let Some(acc) = gh {
            return self.forge_clone(&acc.id, &name, dir).await;
        }
        let src = if short.is_some() || page {
            format!("https://{path}.git")
        } else {
            u.to_string()
        };
        self.clone_into(&path, dir, "git".into(), vec!["clone".into(), src])
            .await
    }

    pub fn compose_target(&self, sid: &str) -> R<Target> {
        let s = self.session(sid)?;
        if !exists(&s.cwd) {
            anyhow::bail!("{} no longer exists", s.cwd);
        }
        let p = self.project(&s.project_id)?;
        let cfg = load_repo_config(&s.cwd);
        let main = p
            .repos
            .iter()
            .find(|r| r.name == s.repo)
            .map(|r| r.path.clone());
        let slot = self.slot_for(&s.cwd, main.as_deref());
        let branch = if is_repo(&s.cwd) {
            current_branch(&s.cwd)
        } else {
            None
        };
        let name = if p.repos.len() > 1 {
            format!("{}-{}", p.name, s.repo)
        } else {
            p.name.clone()
        };
        let project = sv::compose_project(&name, branch.as_deref(), slot);
        let env = sv::port_env(&cfg.services.ports, slot);
        let mut files = sv::compose_files(&s.cwd, &cfg);
        let moved = self.slot_file(&project);
        if !files.is_empty() && slot > 0 && exists(&moved) {
            files.push(moved);
        }
        let target = (!files.is_empty()).then(|| ComposeTarget {
            cwd: s.cwd.clone(),
            files,
            project: project.clone(),
            env: env.clone(),
        });
        Ok(Target {
            target,
            slot,
            project,
            cwd: s.cwd,
            env,
        })
    }

    fn slot_file(&self, project: &str) -> String {
        join(
            &self.paths.state.to_string_lossy(),
            &format!("compose/{project}.yml"),
        )
    }

    async fn prepare_slot(&self, t: ComposeTarget, slot: u32) -> R<ComposeTarget> {
        let file = self.slot_file(&t.project);
        let base = ComposeTarget {
            files: t.files.iter().filter(|f| **f != file).cloned().collect(),
            ..t.clone()
        };
        if slot == 0 {
            return Ok(base);
        }
        let unmoved: BTreeMap<String, String> = t
            .env
            .iter()
            .map(|(k, v)| {
                let n = if k == "SATURN_SLOT" {
                    "0".to_string()
                } else {
                    (v.parse::<i64>().unwrap_or(0) - (slot * PORT_STEP) as i64).to_string()
                };
                (k.clone(), n)
            })
            .collect();
        let cfg = sv::compose(
            &ComposeTarget {
                env: unmoved,
                ..base.clone()
            },
            &args(&["config", "--format", "json"]),
            Duration::from_secs(30),
        )
        .await?;
        match sv::slot_override(&cfg, slot) {
            None => {
                let _ = std::fs::remove_file(&file);
                Ok(base)
            }
            Some(text) => {
                std::fs::create_dir_all(dirname(&file))?;
                std::fs::write(&file, text)?;
                let mut files = base.files.clone();
                files.push(file);
                Ok(ComposeTarget { files, ..base })
            }
        }
    }

    pub async fn services_get(&self, sid: &str) -> R<ServicesState> {
        let t = self.compose_target(sid)?;
        let (busy, error) = {
            let m = self.m();
            (
                m.svc_busy.get(&t.cwd).cloned(),
                m.svc_error.get(&t.cwd).cloned(),
            )
        };
        let mut state = ServicesState {
            session_id: sid.into(),
            cwd: t.cwd.clone(),
            compose: t.target.as_ref().map(|x| x.files[0].clone()),
            project: t.project.clone(),
            slot: t.slot,
            env: t.env.clone(),
            services: vec![],
            busy,
            error,
        };
        let Some(target) = t.target else {
            return Ok(state);
        };
        if !exists(&target.files[0]) {
            state.error = Some(format!("{} does not exist", target.files[0]));
            return Ok(state);
        }
        let d = Duration::from_secs(30);
        let (a1, a2, a3) = (
            args(&["config", "--services"]),
            args(&["ps", "-a", "--format", "json"]),
            args(&[
                "logs",
                "--since",
                "10m",
                "--timestamps",
                "--no-color",
                "--tail",
                "2000",
            ]),
        );
        let (names, ps, logs) = tokio::join!(
            sv::compose(&target, &a1, d),
            sv::compose(&target, &a2, d),
            sv::compose(&target, &a3, d)
        );
        match (names, ps) {
            (Ok(names), Ok(ps)) => {
                let rows = sv::parse_ps(&ps);
                let running: Vec<String> = rows
                    .iter()
                    .filter(|r| r.info.state == ServiceState::Running)
                    .map(|r| r.container.clone())
                    .collect();
                let stats = if running.is_empty() {
                    String::new()
                } else {
                    let mut a = vec![
                        "stats".to_string(),
                        "--no-stream".into(),
                        "--format".into(),
                        "json".into(),
                    ];
                    a.extend(running);
                    fg::run("docker", &a).await.unwrap_or_default()
                };
                let list: Vec<String> = names
                    .lines()
                    .filter(|l| !l.is_empty())
                    .map(String::from)
                    .collect();
                state.services = sv::merge_services(
                    &list,
                    &rows,
                    &sv::parse_stats(&stats),
                    &sv::error_counts(&logs.unwrap_or_default()),
                );
            }
            (Err(e), _) | (_, Err(e)) => state.error = Some(e.to_string()),
        }
        Ok(state)
    }

    pub async fn services_action(
        &self,
        sid: &str,
        action: ServiceAction,
        service: Option<&str>,
    ) -> R<ServicesState> {
        let t = self.compose_target(sid)?;
        let Some(target) = t.target else {
            anyhow::bail!("no compose file found in this checkout")
        };
        let label = {
            let mut m = self.m();
            if let Some(b) = m.svc_busy.get(&t.cwd) {
                anyhow::bail!("still busy: {b}");
            }
            let verb = if action == ServiceAction::Build {
                "rebuild"
            } else {
                action.as_str()
            };
            let label = match service {
                Some(s) => format!("{verb} {s}"),
                None => verb.to_string(),
            };
            m.svc_busy.insert(t.cwd.clone(), label.clone());
            m.svc_error.remove(&t.cwd);
            label
        };
        let me = self.arc();
        let (sid2, cwd, slot, svc) = (
            sid.to_string(),
            t.cwd.clone(),
            t.slot,
            service.map(String::from),
        );
        tokio::spawn(async move {
            let ready = if action == ServiceAction::Down {
                Ok(target)
            } else {
                me.prepare_slot(target, slot).await
            };
            let long = matches!(action, ServiceAction::Up | ServiceAction::Build);
            let res = match ready {
                Ok(r) => sv::compose(
                    &r,
                    &sv::action_args(action, svc.as_deref()),
                    Duration::from_secs(if long { 900 } else { 120 }),
                )
                .await
                .map(|_| ()),
                Err(e) => Err(e),
            };
            {
                let mut m = me.m();
                if let Err(e) = res {
                    m.svc_error.insert(cwd.clone(), format!("{label}: {e}"));
                }
                m.svc_busy.remove(&cwd);
            }
            if me.is_closed() {
                return;
            }
            if let Ok(st) = me.services_get(&sid2).await {
                me.emit("services.changed", &st);
            }
        });
        let state = self.services_get(sid).await?;
        self.emit("services.changed", &state);
        Ok(state)
    }

    pub async fn services_logs(
        &self,
        sid: &str,
        service: &str,
        since: Option<&str>,
        tail: i64,
    ) -> R<Vec<String>> {
        let Some(t) = self.compose_target(sid)?.target else {
            anyhow::bail!("no compose file in this checkout")
        };
        let mut a = args(&["logs", "--timestamps", "--no-color", "--no-log-prefix"]);
        match since {
            Some(s) => a.extend(args(&["--since", s, "--tail", "5000"])),
            None => a.extend(["--tail".to_string(), tail.clamp(1, 5000).to_string()]),
        }
        a.push(service.into());
        let out = sv::compose(&t, &a, Duration::from_secs(30)).await?;
        Ok(out
            .lines()
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect())
    }

    pub fn services_shell(&self, sid: &str, service: &str) -> R<Session> {
        let s = self.session(sid)?;
        let Some(t) = self.compose_target(sid)?.target else {
            anyhow::bail!("no compose file in this checkout")
        };
        let mut inner = vec!["docker".to_string()];
        inner.extend(sv::compose_args(
            &t,
            &args(&[
                "exec",
                service,
                "sh",
                "-c",
                "command -v bash >/dev/null && exec bash || exec sh",
            ]),
        ));
        self.start(
            &self.project(&s.project_id)?,
            StartInput {
                repo: Some(s.repo),
                kind: Some(SessionKind::Shell),
                inner: Some(inner),
                title: format!("{service} shell"),
                cwd: Some(s.cwd),
                env: t.env.clone(),
                ..Default::default()
            },
        )
    }

    pub fn run_tests(&self, sid: &str, name: &str) -> R<TestRun> {
        let s = self.session(sid)?;
        let cfg = load_repo_config(&s.cwd);
        let Some(def) = cfg.tests.iter().find(|t| t.name == name).cloned() else {
            if cfg.errors.is_empty() {
                anyhow::bail!("no test called {name}");
            }
            anyhow::bail!("{}", cfg.errors.join("\n"));
        };
        self.start_test(s, def, id())
    }

    /// The caller resolves the test by name and verifies its definition just
    /// before dispatch. Workflow IDs are reserved durably before any effect.
    pub(crate) fn start_test(&self, s: Session, def: TestDef, run_id: String) -> R<TestRun> {
        let sid = s.id.as_str();
        let name = def.name.as_str();
        let report_file = def.report.clone().or_else(|| {
            def.reporter.as_ref().map(|_| {
                join(
                    &self.paths.state.to_string_lossy(),
                    &format!("reports/{run_id}.xml"),
                )
            })
        });
        let rf = report_file.clone().unwrap_or_default();
        let fill = |v: &str| v.replace("{report}", &rf);
        let command = match &def.reporter {
            Some(r) => format!(
                "{} {}",
                def.run,
                r.args
                    .iter()
                    .map(|a| quote(&fill(a)))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            None => def.run.clone(),
        };
        let mut env = self.slot_env(&s);
        if let Some(r) = &def.reporter {
            for (k, v) in &r.env {
                env.insert(k.clone(), fill(v));
            }
        }
        let run = TestRun {
            id: run_id,
            session_id: sid.into(),
            name: name.into(),
            command,
            cwd: match &def.dir {
                Some(d) => resolve(&join(&s.cwd, d)),
                None => s.cwd.clone(),
            },
            status: TestStatus::Running,
            started_at: now(),
            ended_at: None,
            passed: 0,
            failed: 0,
            skipped: 0,
            failures: vec![],
            output: String::new(),
        };
        self.store.save_run(&run);
        self.emit("test.changed", &run);
        let me = self.me();
        let (dir, keep, report) = (def.dir.clone(), def.report.is_some(), report_file.clone());
        use std::sync::atomic::{AtomicBool, Ordering};
        let notified = AtomicBool::new(false);
        let update = Box::new(move |r: &TestRun| {
            let Some(c) = me.upgrade() else { return };
            let mut done = r.clone();
            if let Some(d) = &dir {
                for f in &mut done.failures {
                    f.file = f.file.as_ref().map(|x| join(d, x));
                }
            }
            c.store.save_run(&done);
            c.emit("test.changed", &done);
            if r.status != TestStatus::Running
                && let Some(host) = &c.rune
                && !notified.swap(true, Ordering::Relaxed)
            {
                host.finished(saturn_rune::Test {
                    id: r.id.clone(),
                    session_id: r.session_id.clone(),
                    name: r.name.clone(),
                    status: r.status.as_str().into(),
                });
            }
            if r.status != TestStatus::Running
                && !keep
                && let Some(rf) = &report
            {
                let _ = std::fs::remove_file(rf);
            }
        });
        let fut = saturn_repo::tests_run::run_test(saturn_repo::tests_run::RunOpts {
            run: run.clone(),
            shell: self.config().shell,
            report: report_file,
            env,
            update,
        })?;
        tokio::spawn(fut);
        Ok(run)
    }
}

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}
