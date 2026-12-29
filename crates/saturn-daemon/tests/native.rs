//! Public, process-level Saturn RPC regressions. Every server and agent gets
//! an isolated home, loopback listener and throwaway repository. The test
//! process itself never mutates its environment or the user's configuration.
#![cfg(unix)]
#![forbid(unsafe_code)]

use anyhow::{Context, Result, bail, ensure};
use saturn_client::SaturnClient;
use serde_json::{Value, json};
use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    sync::mpsc,
    time::{sleep, timeout},
};

#[path = "native/automation.rs"]
mod automation;
#[path = "native/board.rs"]
mod board;
#[path = "native/chat.rs"]
mod chat;
#[path = "native/context.rs"]
mod context;
#[path = "native/daemon.rs"]
mod daemon;
#[path = "native/forge.rs"]
mod forge;
#[path = "native/http.rs"]
mod http;
#[path = "native/hub.rs"]
mod hub;
#[path = "native/images.rs"]
mod images;
#[path = "native/import.rs"]
mod import;
#[path = "native/mcp.rs"]
mod mcp;
#[path = "native/members.rs"]
mod members;
#[path = "native/notifications.rs"]
mod notifications;
#[path = "native/orchestrator.rs"]
mod orchestrator;
#[path = "native/pi.rs"]
mod pi;
#[path = "native/projects.rs"]
mod projects;
#[path = "native/push.rs"]
mod push;
#[path = "native/settle.rs"]
mod settle;
#[path = "native/uploads.rs"]
mod uploads;
#[path = "native/updates.rs"]
mod updates;
#[path = "native/workers.rs"]
mod workers;

const LIMIT: Duration = Duration::from_secs(18);
const BIN: &str = env!("CARGO_BIN_EXE_saturnd");

/// Build a scratch repository. The same setup marker and deterministic test
/// output are used for worktree recovery, failed test and worker queue cases.
struct Home {
    root: tempfile::TempDir,
    repo: PathBuf,
    name: String,
}

fn private(home: &Path, binary: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(binary);
    command
        .env_clear()
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .env("SHELL", "/bin/sh")
        .env("LC_ALL", "C.UTF-8")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "Team")
        .env("GIT_COMMITTER_NAME", "Team")
        .env("GIT_AUTHOR_EMAIL", "team@example.invalid")
        .env("GIT_COMMITTER_EMAIL", "team@example.invalid")
        .env("SATURN_HOME", home)
        .env("SATURN_ENV_PROBE", "1")
        .env("SATURN_IT_FORGE", "local-test-value")
        .env("CLAUDE_CONFIG_DIR", home.join("claude"))
        .env("PI_CODING_AGENT_DIR", home.join("pi"))
        .env("PI_CODING_AGENT_SESSION_DIR", home.join("pi/sessions"))
        .env("PI_OFFLINE", "1")
        .env("PI_SKIP_VERSION_CHECK", "1")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("TOKIO_WORKER_THREADS", "2")
        .current_dir(home)
        .kill_on_drop(true);
    command
}

impl Home {
    async fn new(name: &str) -> Result<Self> {
        let root = tempfile::Builder::new()
            .prefix("saturn-native-test-")
            .tempdir()?;
        let base = root.path();
        let repo = base.join("demo");
        fs::create_dir_all(repo.join("src"))?;
        fs::create_dir_all(base.join("config"))?;
        fs::create_dir_all(base.join("claude/projects/demo"))?;
        fs::create_dir_all(base.join("pi/sessions"))?;
        let agent = base.join("fixture");
        fs::write(&agent, include_str!("native/fixture.py"))?;
        fs::set_permissions(&agent, fs::Permissions::from_mode(0o700))?;
        let cli = agent.display();
        fs::write(
            base.join("config/config.toml"),
            format!(
                r#"[daemon]
shell = '/bin/sh'
name = '{name}'
[agents.echo]
run = 'echo agent: {{prompt}}'
[agents.claude]
run = '{cli} --model {{model}} {{prompt}}'
chat = 'claude'
[agents.fake]
run = '{cli} --model {{model}} {{prompt}}'
chat = 'claude'
[agents.acpfake]
run = '{cli} {{prompt}}'
chat = 'acp'
acp = '{cli} --acp'
resume = '{cli} --acp-cli --resume {{ref}}'
models = ['m1','m2']
[agents.acpimg]
run = '{cli} {{prompt}}'
chat = 'acp'
acp = '{cli} --acp --images'
resume = '{cli} --acp-cli --resume {{ref}}'
[settle]
run = 'head -c 33'
[forge.github]
enabled = false
[update]
repo = '{}'
agents = false
"#,
                repo.display()
            ),
        )?;
        fs::write(repo.join("src/a.js"), "export const x = 1;\n")?;
        fs::write(repo.join(".gitignore"), ".setup-ran\n")?;
        fs::write(
            repo.join("saturn.toml"),
            r#"setup = ["n=0; while test -f \"$HOME/delay\" && test $n -lt 100; do n=$((n+1)); sleep 0.1; done; touch .setup-ran"]
[commands]
hello = "echo hello"
[tests.unit]
run = "echo 'src/a.js:1: boom'; echo 'Tests:       1 failed, 2 passed, 3 total'; exit 1"
"#,
        )?;
        let home = Self {
            root,
            repo,
            name: name.into(),
        };
        home.git(&["init", "-b", "main"]).await?;
        home.git(&["add", "-A"]).await?;
        home.git(&["commit", "-qm", "init"]).await?;
        Ok(home)
    }

    fn path(&self) -> &Path {
        self.root.path()
    }

    fn append_config(&self, toml: &str) -> Result<()> {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(self.path().join("config/config.toml"))?;
        Ok(writeln!(file, "\n{toml}")?)
    }

    async fn git(&self, args: &[&str]) -> Result<String> {
        self.git_at(&self.repo, args).await
    }

    async fn git_at(&self, dir: &Path, args: &[&str]) -> Result<String> {
        let response = timeout(
            LIMIT,
            private(self.path(), "git")
                .current_dir(dir)
                .args(args)
                .output(),
        )
        .await??;
        ensure!(
            response.status.success(),
            "fixture git {args:?}: {}",
            String::from_utf8_lossy(&response.stderr)
        );
        Ok(String::from_utf8(response.stdout)?.trim().to_owned())
    }

    async fn server(&self) -> Result<(Child, SaturnClient, String, String)> {
        let mut child = private(self.path(), BIN)
            .args(["--host", "127.0.0.1", "--port", "0", "--desktop-child"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut out = BufReader::new(child.stdout.take().unwrap()).lines();
        let line = timeout(LIMIT, out.next_line())
            .await??
            .context("daemon exited before binding")?;
        let (_, address) = line
            .split_once(" listening on ")
            .context("unexpected daemon greeting")?;
        ensure!(address.starts_with("127.0.0.1:"));
        let url = format!("ws://{address}");
        let token = fs::read_to_string(self.path().join("state/token"))?
            .trim()
            .to_owned();
        ensure!(!token.is_empty());
        let client = SaturnClient::new(&url, Some(&token), false)?;
        timeout(LIMIT, client.connect()).await??;
        Ok((child, client, url, token))
    }

    async fn open(self) -> Result<Daemon> {
        let (child, client, url, token) = self.server().await?;
        let mut daemon = Daemon {
            child,
            client,
            url,
            token,
            project: Value::Null,
            home: self,
        };
        let project = daemon
            .call(
                "projects.add",
                json!({
                    "paths":[daemon.home.repo],
                    "name":"demo"
                }),
            )
            .await?;
        daemon.project = project["id"].clone();
        ensure!(daemon.project.is_string());
        Ok(daemon)
    }
}

struct Daemon {
    child: Child,
    client: SaturnClient,
    url: String,
    token: String,
    project: Value,
    home: Home,
}

impl Daemon {
    async fn new(name: &str) -> Result<Self> {
        Home::new(name).await?.open().await
    }

    async fn shutdown(&mut self) -> Result<()> {
        self.client.close();
        drop(self.child.stdin.take());
        ensure!(
            timeout(LIMIT, self.child.wait()).await??.success(),
            "unclean daemon shutdown"
        );
        Ok(())
    }

    async fn restart(&mut self) -> Result<()> {
        self.shutdown().await?;
        self.reopen().await
    }

    async fn reopen(&mut self) -> Result<()> {
        (self.child, self.client, self.url, self.token) = self.home.server().await?;
        Ok(())
    }

    async fn stop(mut self) -> Result<()> {
        self.shutdown().await
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        timeout(LIMIT, self.client.call(method, params))
            .await
            .with_context(|| format!("timeout calling {method}"))?
    }

    async fn denied(&self, method: &str, params: Value, expected: &str) -> Result<()> {
        let error = self
            .call(method, params)
            .await
            .expect_err("the operation should be denied");
        ensure!(
            error.to_string().contains(expected),
            "{method} returned {error}, expected {expected}"
        );
        Ok(())
    }

    async fn wait(
        &self,
        method: &str,
        params: Value,
        condition: impl Fn(&Value) -> bool,
    ) -> Result<Value> {
        timeout(LIMIT, async {
            loop {
                let state = self.call(method, params.clone()).await?;
                if condition(&state) {
                    return Ok(state);
                }
                sleep(Duration::from_millis(32)).await;
            }
        })
        .await
        .with_context(|| format!("timed out waiting for {method}"))?
    }

    fn events(&self, name: &str) -> Events {
        let (tx, rx) = mpsc::unbounded_channel();
        let stop = self.client.on(name, move |v| {
            let _ = tx.send(v.clone());
        });
        Events {
            rx,
            stop: Some(Box::new(stop)),
        }
    }

    async fn start(&self, params: Value) -> Result<Value> {
        let mut defaults = json!({"projectId":self.project,"agent":"fake","model":"m","view":"chat","access":"ask"});
        defaults
            .as_object_mut()
            .unwrap()
            .extend(params.as_object().unwrap().clone());
        let session = self.call("compose.start", defaults).await?;
        ensure!(session["id"].is_string());
        Ok(session["id"].clone())
    }

    async fn chat(&self, prompt: &str) -> Result<Value> {
        self.start(json!({"prompt":prompt})).await
    }

    async fn shell(&self) -> Result<Value> {
        Ok(self
            .call(
                "sessions.create",
                json!({"projectId":self.project,"kind":"shell"}),
            )
            .await?["id"]
            .clone())
    }

    async fn answer(&self, id: &Value, expected: &str) -> Result<Value> {
        self.wait("chat.get", json!({"id":id}), |state| {
            state["ready"] == true
                && state["busy"] == false
                && state["items"]
                    .as_array()
                    .and_then(|x| x.last())
                    .is_some_and(|last| {
                        last["kind"] == "assistant"
                            && last["text"]
                                .as_str()
                                .is_some_and(|text| text.contains(expected))
                    })
        })
        .await
        .with_context(|| format!("waiting for the answer {expected:?}"))
    }

    async fn approval(&self, id: &Value) -> Result<Value> {
        let state = self
            .wait("chat.get", json!({"id":id}), |state| {
                state["approvals"][0]["id"].is_string()
            })
            .await?;
        Ok(state["approvals"][0].clone())
    }
}

struct Events {
    rx: mpsc::UnboundedReceiver<Value>,
    stop: Option<Box<dyn FnOnce() + Send>>,
}

impl Drop for Events {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop()
        }
    }
}

impl Events {
    async fn next(&mut self, mut matches: impl FnMut(&Value) -> bool) -> Result<Value> {
        timeout(LIMIT, async {
            while let Some(value) = self.rx.recv().await {
                if matches(&value) {
                    return Ok(value);
                }
            }
            bail!("event stream closed")
        })
        .await
        .context("expected event did not arrive")?
    }
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().expect("expected an RPC array")
}

fn string(value: &Value) -> &str {
    value.as_str().expect("expected an RPC string")
}
