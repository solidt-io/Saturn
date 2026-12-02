//! Saturn's own updates and those of the agent CLIs: checks in the background, installs on request.
//! Installing Saturn runs `saturn update --apply` outside saturnd, since it ends by restarting saturnd.

use std::process::Stdio;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;
use saturn_base::agents::{agent_binary, which};
use saturn_base::protocol::{AgentUpdate, Build, InstallMethod, UpdateJobState, UpdateStatus};
use saturn_base::update::{
    self as up, Channel, changes, fetch_latest, previous_build, read_job, running_build,
    update_settings, version_of,
};

use crate::core::{Core, R};
use crate::util::now;

/// How each agent CLI Saturn knows tells its newest version and updates itself.
struct Spec {
    bin: &'static str,
    npm: Option<&'static str>,
    update: &'static [&'static str],
}

const SPECS: &[Spec] = &[
    Spec {
        bin: "claude",
        npm: Some("@anthropic-ai/claude-code"),
        update: &["update"],
    },
    Spec {
        bin: "codex",
        npm: Some("@openai/codex"),
        update: &["update"],
    },
    Spec {
        bin: "pi",
        npm: Some("@earendil-works/pi-coding-agent"),
        update: &["update", "self"],
    },
    Spec {
        bin: "gemini",
        npm: Some("@google/gemini-cli"),
        update: &[],
    },
    Spec {
        bin: "opencode",
        npm: Some("opencode-ai"),
        update: &["upgrade"],
    },
];

const CHECK_EVERY: Duration = Duration::from_secs(3600);

static VERSION_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d+\.\d+\.\d+[\w.+-]*").unwrap());
static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .user_agent("saturn")
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap_or_default()
});

#[derive(Default)]
pub struct UpdateState {
    latest: Option<Build>,
    changes: Vec<saturn_base::protocol::Change>,
    checked: Option<i64>,
    checking: bool,
    error: Option<String>,
    agents: Vec<AgentUpdate>,
}

fn method_of(spec: &Spec, real: &str) -> InstallMethod {
    if real.starts_with("/nix/store/") {
        InstallMethod::Nix
    } else if !spec.update.is_empty() {
        InstallMethod::SelfUpdate
    } else if real.contains("/node_modules/") && spec.npm.is_some() {
        InstallMethod::Npm
    } else {
        InstallMethod::Other
    }
}

fn command_of(spec: &Spec, path: &str, method: InstallMethod) -> Option<Vec<String>> {
    match method {
        InstallMethod::SelfUpdate => Some(
            std::iter::once(path.to_string())
                .chain(spec.update.iter().map(|s| s.to_string()))
                .collect(),
        ),
        InstallMethod::Npm => Some(vec![
            "npm".into(),
            "install".into(),
            "-g".into(),
            format!("{}@latest", spec.npm?),
        ]),
        _ => None,
    }
}

fn newer(latest: &str, current: &str) -> bool {
    matches!((version_of(latest), version_of(current)), (Some(l), Some(c)) if l > c)
}

async fn run(argv: &[String], wait: Duration) -> R<String> {
    let mut cmd = tokio::process::Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .env_clear()
        .envs(saturn_base::env::inherited_env())
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(wait, cmd.output())
        .await
        .map_err(|_| anyhow::anyhow!("{} took too long", argv.join(" ")))??;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if !out.status.success() {
        let tail: Vec<&str> = text.lines().rev().take(6).collect();
        anyhow::bail!(
            "{} failed: {}",
            argv.join(" "),
            tail.into_iter().rev().collect::<Vec<_>>().join("\n")
        );
    }
    Ok(text)
}

async fn installed_version(path: &str) -> Option<String> {
    let out = run(
        &[path.to_string(), "--version".into()],
        Duration::from_secs(15),
    )
    .await
    .ok()?;
    VERSION_RE.find(&out).map(|m| m.as_str().to_string())
}

async fn npm_latest(pkg: &str) -> R<String> {
    #[derive(serde::Deserialize)]
    struct Latest {
        version: String,
    }
    let url = format!("https://registry.npmjs.org/{pkg}/latest");
    Ok(HTTP
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json::<Latest>()
        .await?
        .version)
}

impl Core {
    fn up(&self) -> std::sync::MutexGuard<'_, UpdateState> {
        self.updates.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn updates_unchecked(&self) -> bool {
        let s = self.up();
        s.checked.is_none() && !s.checking
    }

    /// saturnd runs from an install, so it checks for updates by itself.
    pub fn is_installed(&self) -> bool {
        saturn_base::update::runs_from_install(&self.paths)
    }

    pub fn update_status(&self) -> UpdateStatus {
        let cfg =
            update_settings(&saturn_base::config::read_raw(&self.paths.config).unwrap_or_default());
        let current = running_build(&self.paths);
        let job = read_job(&self.paths);
        let log = job
            .as_ref()
            .map(|_| up::log_tail(&self.paths, 12))
            .unwrap_or_default();
        let s = self.up();
        let available = match (&s.latest, &current) {
            (Some(l), Some(c)) => l.commit != c.commit,
            (Some(_), None) => self.is_installed(),
            _ => false,
        };
        UpdateStatus {
            channel: cfg.channel.key(),
            repo: cfg.repo,
            current,
            latest: s.latest.clone(),
            available,
            changes: if available { s.changes.clone() } else { vec![] },
            previous: previous_build(&self.paths),
            checked: s.checked,
            checking: s.checking,
            error: s.error.clone(),
            job,
            log,
            agents: s.agents.clone(),
        }
    }

    fn emit_update(&self) {
        self.emit("update.changed", &self.update_status());
    }

    /// Looks up what the channel points at and which agent CLIs have a newer version.
    pub async fn check_updates(self: &Arc<Self>) {
        {
            let mut s = self.up();
            if s.checking {
                return;
            }
            s.checking = true;
        }
        self.emit_update();
        let c = self.clone();
        let saturn = tokio::task::spawn_blocking(move || {
            let cfg = update_settings(
                &saturn_base::config::read_raw(&c.paths.config).unwrap_or_default(),
            );
            let latest = fetch_latest(&c.paths, &cfg.repo, &cfg.channel)?;
            let list = running_build(&c.paths)
                .map(|b| changes(&c.paths, &b.commit, &latest.commit, 30))
                .unwrap_or_default();
            let build = Build {
                commit: latest.commit,
                time: latest.time,
                dirty: false,
                channel: Some(cfg.channel.key()),
            };
            anyhow::Ok((build, list))
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|r| r);
        let raw = saturn_base::config::read_raw(&self.paths.config).unwrap_or_default();
        let agents = if update_settings(&raw).agents {
            self.check_agents().await
        } else {
            vec![]
        };
        {
            let mut s = self.up();
            match saturn {
                Ok((b, list)) => {
                    s.latest = Some(b);
                    s.changes = list;
                    s.error = None;
                }
                Err(e) => {
                    s.latest = None;
                    s.changes.clear();
                    s.error = Some(format!("{e:#}"));
                }
            }
            s.agents = agents;
            s.checked = Some(now());
            s.checking = false;
        }
        self.emit_update();
    }

    async fn check_agents(&self) -> Vec<AgentUpdate> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for a in self.config().agents {
            let Some(bin) = agent_binary(&a.run) else {
                continue;
            };
            let Some(spec) = SPECS.iter().find(|s| s.bin == bin) else {
                continue;
            };
            let Some(path) = which(&bin, None) else {
                continue;
            };
            let path = path.to_string_lossy().into_owned();
            if !seen.insert(path.clone()) {
                continue;
            }
            let real = std::fs::canonicalize(&path)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or(path.clone());
            let method = method_of(spec, &real);
            let (current, latest) = tokio::join!(installed_version(&path), async {
                match spec.npm {
                    Some(pkg) => npm_latest(pkg).await.map(Some),
                    None => Ok(None),
                }
            });
            let (latest, error) = match latest {
                Ok(l) => (l, None),
                Err(e) => (
                    None,
                    Some(format!("Could not look up the newest version: {e}")),
                ),
            };
            let available = matches!((&latest, &current), (Some(l), Some(c)) if newer(l, c));
            let updating = self
                .up()
                .agents
                .iter()
                .any(|x| x.path == path && x.updating);
            out.push(AgentUpdate {
                name: a.name.clone(),
                command: command_of(spec, &path, method).map(|c| c.join(" ")),
                path,
                current,
                latest,
                available,
                method,
                updating,
                error,
            });
        }
        out
    }

    /// Runs an agent CLI's own update, then reads its version again.
    pub async fn update_agent(self: &Arc<Self>, name: &str) -> R<()> {
        let (path, method) = {
            let s = self.up();
            let a = s
                .agents
                .iter()
                .find(|a| a.name == name)
                .ok_or_else(|| anyhow::anyhow!("No update known for {name}; check first"))?;
            if a.updating {
                anyhow::bail!("{name} is already updating");
            }
            (a.path.clone(), a.method)
        };
        let bin = std::path::Path::new(&path)
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or_default()
            .to_string();
        let spec = SPECS
            .iter()
            .find(|s| s.bin == bin)
            .ok_or_else(|| anyhow::anyhow!("Unknown agent {name}"))?;
        let argv = command_of(spec, &path, method).ok_or_else(|| match method {
            InstallMethod::Nix => anyhow::anyhow!(
                "{name} comes from Nix; update it in your NixOS or home-manager config"
            ),
            _ => anyhow::anyhow!(
                "Saturn doesn't know how {name} was installed, so it can't update it"
            ),
        })?;
        self.set_agent(&path, |a| {
            a.updating = true;
            a.error = None;
        });
        let res = run(&argv, Duration::from_secs(600)).await;
        let version = installed_version(&path).await;
        self.set_agent(&path, |a| {
            a.updating = false;
            if let Some(v) = &version {
                a.current = Some(v.clone());
            }
            a.available = matches!((&a.latest, &a.current), (Some(l), Some(c)) if newer(l, c));
            a.error = res.as_ref().err().map(|e| format!("{e:#}"));
        });
        res.map(|_| ())
    }

    fn set_agent(&self, path: &str, f: impl Fn(&mut AgentUpdate)) {
        for a in self.up().agents.iter_mut().filter(|a| a.path == path) {
            f(a);
        }
        self.emit_update();
    }

    /// Starts installing the channel's build (and saves it as the channel), or going back to the previous one.
    pub fn start_update(self: &Arc<Self>, channel: Option<&str>, rollback: bool) -> R<()> {
        if read_job(&self.paths)
            .is_some_and(|j| j.state == UpdateJobState::Running && now() - j.started < 3600)
        {
            anyhow::bail!("An update is already running");
        }
        let args: Vec<String> = if rollback {
            vec!["update".into(), "--apply-rollback".into()]
        } else {
            let ch = match channel {
                Some(c) => Channel::parse(c)?,
                None => {
                    update_settings(
                        &saturn_base::config::read_raw(&self.paths.config).unwrap_or_default(),
                    )
                    .channel
                }
            };
            up::save_channel(&self.paths, &ch)?;
            vec!["update".into(), "--apply".into(), ch.key()]
        };
        spawn_detached(&args)?;
        self.follow_job();
        Ok(())
    }

    /// Sends the update's progress to clients while it runs; saturnd usually restarts at its end.
    fn follow_job(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut last = String::new();
            for _ in 0..3600 {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let Some(c) = weak.upgrade() else { return };
                if c.is_closed() {
                    return;
                }
                let job = read_job(&c.paths);
                let mark = format!("{job:?}{:?}", up::log_tail(&c.paths, 1));
                if mark != last {
                    last = mark;
                    c.emit_update();
                }
                if job.is_some_and(|j| j.state != UpdateJobState::Running) {
                    return;
                }
            }
        });
    }

    /// Checks an hour apart when saturnd runs from an install.
    pub fn start_update_checks(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let start = tokio::time::Instant::now() + Duration::from_secs(60);
            let mut t = tokio::time::interval_at(start, CHECK_EVERY);
            loop {
                t.tick().await;
                let Some(c) = weak.upgrade() else { return };
                if c.is_closed() {
                    return;
                }
                if c.is_installed() {
                    c.check_updates().await;
                }
            }
        });
    }
}

/// Runs `saturn <args>` where a restart of saturnd doesn't end it: its own systemd unit when saturnd runs
/// under systemd, otherwise its own session.
fn spawn_detached(args: &[String]) -> R<()> {
    let exe = std::env::current_exe()?;
    let saturn = exe.with_file_name("saturn");
    let saturn = if saturn.exists() {
        saturn
    } else {
        "saturn".into()
    };
    let env = saturn_base::env::inherited_env();
    if std::env::var_os("INVOCATION_ID").is_some() && which("systemd-run", None).is_some() {
        let mut cmd = std::process::Command::new("systemd-run");
        cmd.args(["--user", "--collect", "--quiet", "--unit", "saturn-update"]);
        for k in [
            "PATH",
            "SATURN_HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "NIX_PATH",
        ] {
            if let Some(v) = env.get(k) {
                cmd.arg(format!("--setenv={k}={v}"));
            }
        }
        let out = cmd
            .arg("--")
            .arg(&saturn)
            .args(args)
            .stdin(Stdio::null())
            .output()?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if err.contains("already") {
                anyhow::bail!("An update is already running");
            }
            anyhow::bail!("systemd-run failed: {}", err.trim());
        }
        return Ok(());
    }
    use std::os::unix::process::CommandExt;
    let mut cmd = std::process::Command::new(&saturn);
    cmd.args(args)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and only detaches the child from saturnd's session.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_how_an_agent_was_installed() {
        let claude = &SPECS[0];
        let gemini = SPECS.iter().find(|s| s.bin == "gemini").unwrap();
        assert_eq!(
            method_of(claude, "/nix/store/abc-claude/bin/claude"),
            InstallMethod::Nix
        );
        assert_eq!(
            method_of(claude, "/home/u/.local/share/claude/versions/2.1.3"),
            InstallMethod::SelfUpdate
        );
        assert_eq!(
            method_of(
                gemini,
                "/usr/lib/node_modules/@google/gemini-cli/dist/index.js"
            ),
            InstallMethod::Npm
        );
        assert_eq!(method_of(gemini, "/usr/bin/gemini"), InstallMethod::Other);
        assert_eq!(
            command_of(gemini, "/usr/bin/gemini", InstallMethod::Npm)
                .unwrap()
                .join(" "),
            "npm install -g @google/gemini-cli@latest"
        );
        assert_eq!(
            command_of(claude, "/b/claude", InstallMethod::SelfUpdate)
                .unwrap()
                .join(" "),
            "/b/claude update"
        );
    }

    #[test]
    fn compares_versions() {
        assert!(newer("2.1.334", "2.1.333"));
        assert!(!newer("2.1.333", "2.1.333"));
        assert!(!newer("x", "1.0.0"));
        assert_eq!(
            VERSION_RE.find("2.1.333 (Claude Code)").unwrap().as_str(),
            "2.1.333"
        );
        assert_eq!(
            VERSION_RE.find("codex-cli 0.167.0").unwrap().as_str(),
            "0.167.0"
        );
    }
}
