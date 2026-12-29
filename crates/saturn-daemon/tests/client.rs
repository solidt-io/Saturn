//! Public protocol regression tests. Only the CLI adapter needs saturn-base.
//! Each fixture starts a real daemon in its own home, with no GUI, JavaScript
//! runtime, network credentials or external model provider.
use anyhow::{Context, Result, ensure};
use saturn_base::paths::Paths;
use saturn_cli::cli::{self, Ctx};
use saturn_client::{
    ClientError, Connection, Decision, Machine, NotificationKind, Pairing, SaturnClient, Target,
    Workspace,
};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

const LIMIT: Duration = Duration::from_secs(10);

#[path = "../../saturn-client/examples/reference/commands.rs"]
mod reference;

// Speak the CLI's actual stream-json protocol over stdin and stdout. The
// on-disk transcript makes the driver's --resume path independently testable.
// The fixture emits a partial message and waits for an explicit interrupt.
const AGENT: &str = include_str!("../../saturn-client/fixtures/mobile-agent.sh");

#[derive(Clone, Copy, Debug)]
enum Mode {
    Disabled,
    Missing,
    Broken,
    NoRune,
}

struct Daemon {
    child: Child,
    ctx: Ctx,
    root: tempfile::TempDir,
}

impl Daemon {
    async fn start(mode: Mode) -> Result<Self> {
        Self::start_on(mode, "127.0.0.1", false).await
    }

    async fn start_on(mode: Mode, host: &str, also_loopback: bool) -> Result<Self> {
        let root = tempfile::tempdir()?;
        let home = root.path();
        let paths = Paths {
            config: home.join("config"),
            state: home.join("state"),
            data: home.join("data"),
        };
        let repo = home.join("repo");
        fs::create_dir(&paths.config)?;
        fs::create_dir(&repo)?;
        fs::create_dir_all(home.join("claude/projects/demo"))?;
        fs::write(home.join("events"), "")?;
        fs::write(repo.join("tracked"), "fixture\n")?;
        for args in [
            &["init", "-b", "main"][..],
            &["add", "tracked"],
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=saturn@example.invalid",
                "commit",
                "-m",
                "fixture",
            ],
        ] {
            let git = Command::new("git")
                .current_dir(&repo)
                .env_clear()
                .env("HOME", home)
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(args)
                .output()
                .await?;
            ensure!(
                git.status.success(),
                "git fixture: {}",
                String::from_utf8_lossy(&git.stderr)
            );
        }
        let agent = home.join("fake");
        fs::write(&agent, AGENT)?;
        fs::set_permissions(&agent, fs::Permissions::from_mode(0o700))?;
        let enabled = !matches!(mode, Mode::Disabled);
        fs::write(
            paths.config.join("config.toml"),
            format!(
                "[daemon]\nshell='/bin/sh'\nname='fixture'\n[agents.fake]\nrun='{} --model {{model}} {{prompt}}'\nchat='claude'\n[rune]\nenabled={enabled}\n[worktrees]\ncleanup=false\n",
                agent.display()
            ),
        )?;
        if !matches!(mode, Mode::Missing) {
            fs::write(paths.config.join("init.rn"), "pub fn broken( {{")?;
        }
        let mut launch = Command::new(env!("CARGO_BIN_EXE_saturnd"));
        launch
            .env_clear()
            .env("SATURN_HOME", home)
            .env("HOME", home)
            .env("CLAUDE_CONFIG_DIR", home.join("claude"))
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("SATURN_ENV_PROBE", "1")
            .env("SHELL", "/bin/sh")
            .env("TOKIO_WORKER_THREADS", "2")
            .current_dir(home)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .args(["--host", host, "--port", "0", "--desktop-child"]);
        if also_loopback {
            launch.arg("--also-loopback");
        }
        if matches!(mode, Mode::NoRune) {
            launch.arg("--no-rune");
        }
        let mut child = launch.spawn()?;
        let mut out = BufReader::new(child.stdout.take().unwrap()).lines();
        let line = timeout(LIMIT, out.next_line())
            .await??
            .context("saturnd exited")?;
        let (_, address) = line
            .split_once(" listening on ")
            .context("saturnd did not bind")?;
        ensure!(address.starts_with(&format!("{host}:")));
        let token = fs::read_to_string(paths.state.join("token"))?
            .trim()
            .to_owned();
        ensure!(!token.is_empty());
        let ctx = Ctx {
            token: Some(token),
            url: Some(format!("ws://{address}")),
            paths,
            session: None,
            cwd: repo.to_string_lossy().into_owned(),
        };
        Ok(Self { child, ctx, root })
    }

    async fn cli(&self, args: &[&str]) -> Result<String> {
        let mut out = Vec::new();
        let args = args.iter().map(|s| s.to_string()).collect();
        let code = timeout(LIMIT, cli::run(args, &self.ctx, &mut out)).await??;
        ensure!(code == 0, "CLI returned {code}");
        Ok(String::from_utf8(out)?)
    }

    async fn client(&self) -> Result<Workspace> {
        let ui = Workspace::new(
            "local-pairing",
            self.ctx.url.as_deref().unwrap(),
            self.ctx.token.as_deref(),
            false,
        )?;
        ui.connect().await?;
        Ok(ui)
    }

    fn count(&self, event: &str) -> usize {
        fs::read_to_string(self.root.path().join("events"))
            .unwrap()
            .lines()
            .filter(|s| s.split_whitespace().next() == Some(event))
            .count()
    }

    async fn stop(mut self) -> Result<()> {
        drop(self.child.stdin.take());
        ensure!(
            timeout(LIMIT, self.child.wait()).await??.success(),
            "unclean daemon shutdown"
        );
        Ok(())
    }
}

async fn until(ui: &Workspace, what: &str, check: impl Fn() -> bool) -> Result<()> {
    let mut changes = ui.subscribe();
    timeout(LIMIT, async {
        while !check() {
            changes.changed().await?;
        }
        Ok::<(), anyhow::Error>(())
    })
    .await
    .with_context(|| format!("timed out waiting for {what}: {:?}", ui.snapshot()))?
}

fn has(ui: &Workspace, target: &Target, content: &str) -> bool {
    ui.chat(target)
        .is_some_and(|chat| chat.items.iter().any(|item| item.content() == content))
}

fn shell_output(ui: &Workspace, target: &Target, content: &str) -> bool {
    ui.terminal(target)
        .is_some_and(|t| t.scrollback.contains(content))
}

fn session(ui: &Workspace, machine: &Machine, kind: &str) -> Target {
    let state = ui.state(machine).unwrap();
    let mut sessions = state
        .sessions
        .values()
        .filter(|s| s.kind == kind && s.parent_id.is_none());
    let id = sessions.next().expect("session").id.clone();
    assert!(sessions.next().is_none());
    machine.session(id)
}

// Linux routes all of 127/8 locally. Simulate a phone interface without
// exposing this test daemon to the LAN, or relying on a VPN being present.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn phone_and_local_daemon_share_a_chat_only_with_the_owner_token() -> Result<()> {
    let mut daemon = Daemon::start_on(Mode::Missing, "127.0.0.2", true).await?;
    let phone_url = daemon.ctx.url.clone().unwrap();
    let desktop_url = phone_url.replace("127.0.0.2", "127.0.0.1");
    for url in [&phone_url, &desktop_url] {
        let denied = SaturnClient::new(url, Some("wrong-token"), false)?;
        assert!(denied.connect().await.is_err());
    }
    daemon.ctx.url = Some(desktop_url.clone());
    daemon.cli(&["add", "-n", "demo"]).await?;
    daemon.cli(&["new", "-a", "fake", "initial"]).await?;
    let desktop = daemon.client().await?;
    let expected = session(&desktop, &desktop.direct(), "agent");
    daemon.ctx.url = Some(phone_url.clone());
    let phone = daemon.client().await?;
    let actual = session(&phone, &phone.direct(), "agent");
    assert_eq!(expected, actual);
    phone.close();
    desktop.close();
    daemon.stop().await?;
    for url in [&phone_url, &desktop_url] {
        assert!(
            tokio::net::TcpStream::connect(url.trim_start_matches("ws://"))
                .await
                .is_err()
        );
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn additional_listener_is_opt_in_and_startup_is_atomic() -> Result<()> {
    use saturn_daemon::server::{BindOptions, bind_daemon};
    use tokio::net::TcpListener;

    let home = tempfile::tempdir()?;
    let paths = Paths {
        config: home.path().join("config"),
        state: home.path().join("state"),
        data: home.path().join("data"),
    };
    saturn_base::paths::ensure_dirs(&paths)?;
    let reserved = TcpListener::bind("127.0.0.1:0").await?;
    let port = reserved.local_addr()?.port();
    let options = BindOptions {
        disable_rune: true,
        also_loopback: true,
    };
    let failed = bind_daemon(paths.clone(), "127.0.0.2", port, options).await;
    let message = failed
        .err()
        .context("Should fail on occupied loopback")?
        .to_string();
    assert!(message.contains(&format!("127.0.0.1:{port}")));
    // A failed attempt must release its first address. Without the flag,
    // a daemon on the other address needs no access to the reserved port.
    let server =
        saturn_daemon::server::start_daemon_with_options(paths, "127.0.0.2", port, true).await?;
    server.close().await;
    Ok(())
}

async fn baseline(mode: Mode) -> Result<()> {
    let daemon = Daemon::start(mode).await?;
    daemon.cli(&["add", "-n", "demo"]).await?;
    daemon
        .cli(&["shell", "-p", "demo", "-b", "feature/recovery"])
        .await?;
    daemon
        .cli(&["new", "-a", "fake", "-p", "demo", "-m", "small", "initial"])
        .await?;

    let original = daemon.client().await?;
    let machine = original.direct();
    let hello = original.state(&machine).unwrap().hello.unwrap();
    for capability in ["chat", "sessions", "approvals", "pty", "hub"] {
        assert!(hello.supports(capability, 1));
    }
    let enabled = matches!(mode, Mode::Missing | Mode::Broken);
    assert_eq!(hello.supports("rune", 1), enabled);
    let status = original.request(&machine, "rune.status", json!({})).await?;
    assert_eq!(status["enabled"], enabled);
    assert_eq!(status["error"].is_string(), matches!(mode, Mode::Broken));
    assert_eq!(status["commands"], json!([]));

    let chat = session(&original, &machine, "agent");
    let shell = session(&original, &machine, "shell");
    let trees = original
        .request(&machine, "worktrees.list", json!({}))
        .await?;
    let tree = &trees["list"][0];
    assert_eq!(tree["branch"], "feature/recovery");
    assert_eq!(tree["sessions"], 1);
    let worktree = PathBuf::from(tree["path"].as_str().context("missing worktree")?);
    ensure!(worktree.starts_with(daemon.root.path()) && worktree.join("tracked").exists());
    original.attach(&shell, 80, 24).await?;
    original.resize(&shell, 95, 31).await?;
    original
        .input(
            &shell,
            "proof=$((40 + 2)); printf 'ready:%s\\n' \"$proof\"\r",
        )
        .await?;
    until(&original, "live shell", || {
        shell_output(&original, &shell, "ready:42")
    })
    .await?;

    original.open_chat(&chat).await?;
    until(&original, "first CLI reply", || {
        has(&original, &chat, "started")
    })
    .await?;
    original.send(&chat, "need approval").await?;
    until(&original, "tool permission", || {
        original.pending(&chat).len() == 1
    })
    .await?;
    let stale = original.pending(&chat).remove(0);
    original.close();

    // A replacement renderer only has the public protocol and fresh snapshots.
    let replacement = daemon.client().await?;
    let pending = replacement.pending(&chat);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].approval(), stale.approval());
    assert_eq!(daemon.count("decision"), 0);
    assert_eq!(
        replacement.approve(&stale, Decision::Allow).await,
        Err(ClientError::Stale)
    );
    replacement.open_chat(&chat).await?;
    replacement.approve(&pending[0], Decision::Allow).await?;
    assert!(
        replacement
            .approve(&pending[0], Decision::Allow)
            .await
            .is_err()
    );
    until(&replacement, "single approval response", || {
        has(&replacement, &chat, "approved")
    })
    .await?;
    let mut output = Vec::new();
    reference::run(&replacement, &machine, &["list"], &mut output).await?;
    assert!(String::from_utf8(output)?.contains(&chat.session));
    reference::run(
        &replacement,
        &machine,
        &["send", &chat.session, "continue here"],
        &mut Vec::new(),
    )
    .await?;
    until(&replacement, "continuation", || {
        has(&replacement, &chat, "continued")
    })
    .await?;
    let mut history = Vec::new();
    reference::run(
        &replacement,
        &machine,
        &["history", &chat.session],
        &mut history,
    )
    .await?;
    let history: saturn_client::Chat = serde_json::from_slice(&history)?;
    assert!(
        history
            .items
            .iter()
            .any(|item| item.content() == "continued")
    );
    drop(replacement);

    original.connect().await?;
    until(&original, "reconciled history", || {
        ["started", "approved", "continued"]
            .iter()
            .all(|text| has(&original, &chat, text))
    })
    .await?;
    assert!(original.pending(&chat).is_empty());
    assert_eq!(daemon.count("chat"), 1);
    for marker in ["initial", "permission", "decision", "continuation"] {
        assert_eq!(daemon.count(marker), 1, "unexpected {marker} count");
    }
    until(&original, "reattached terminal", || {
        original.terminal(&shell).is_some_and(|t| t.attached)
    })
    .await?;
    let term = original.terminal(&shell).unwrap();
    assert_eq!((term.cols, term.rows), (95, 31));
    original
        .input(&shell, "printf 'survived:%s\\n' \"$proof\"\r")
        .await?;
    until(&original, "original shell state", || {
        shell_output(&original, &shell, "survived:42")
    })
    .await?;
    original.detach(&shell).await?;

    original.send(&chat, "keep working").await?;
    until(&original, "streaming delta", || {
        has(&original, &chat, "partial reply")
    })
    .await?;
    original.interrupt(&chat).await?;
    until(&original, "interrupt acknowledgement", || {
        has(&original, &chat, "interrupted") && original.chat(&chat).is_some_and(|chat| !chat.busy)
    })
    .await?;
    assert_eq!(daemon.count("interrupt"), 1);
    let child = original
        .request(
            &machine,
            "tasks.start",
            json!({
                "parent":chat.session, "agent":"fake", "prompt":"delegate"
            }),
        )
        .await?;
    let child_id = child["id"].as_str().context("task ID")?;
    let result = original
        .request(&machine, "tasks.get", json!({"id":child_id, "wait":5}))
        .await?;
    assert_eq!(result["status"], "done", "{result}");
    assert_eq!(result["result"], "delegated");
    assert_eq!(daemon.count("delegate"), 1);
    original
        .request(&machine, "tasks.stop", json!({"id":child_id}))
        .await?;
    assert!(daemon.cli(&["ls"]).await?.contains(&chat.session));

    // Driver changes require a separate explicit request. A resumed terminal
    // must use exactly the same conversation and history as the original.
    let reference = original.state(&machine).unwrap().sessions[&chat.session]
        .reference
        .clone()
        .context("conversation reference")?;
    original.close_chat(&chat);
    let terminal = original
        .request(
            &machine,
            "sessions.view",
            json!({"id":chat.session, "view":"terminal"}),
        )
        .await?;
    assert_eq!(terminal["ref"], reference);
    original.attach(&chat, 80, 24).await?;
    until(&original, "agent terminal resume", || {
        shell_output(&original, &chat, &format!("resuming {reference}"))
    })
    .await?;
    original.detach(&chat).await?;
    let resumed = original
        .request(
            &machine,
            "sessions.view",
            json!({"id":chat.session,"view":"chat"}),
        )
        .await?;
    assert_eq!(resumed["ref"], reference);
    original.open_chat(&chat).await?;
    assert!(has(&original, &chat, "continued"));
    assert_eq!(daemon.count("terminal"), 1);
    assert_eq!(daemon.count("initial"), 1);
    original
        .request(&machine, "sessions.kill", json!({"id":chat.session}))
        .await?;

    // Explicit cleanup skips active worktrees and can restore an archived one.
    let clean = original
        .request(&machine, "worktrees.clean", json!({}))
        .await?;
    assert_eq!(clean["removed"], json!([]));
    let active = original
        .request(&machine, "worktrees.list", json!({"review":true}))
        .await?;
    assert_eq!(active["review"]["list"], json!([]));
    original
        .request(
            &machine,
            "sessions.archive",
            json!({"id":shell.session, "archived":true}),
        )
        .await?;
    let reviewed = original
        .request(&machine, "worktrees.list", json!({"review":true}))
        .await?;
    assert_eq!(reviewed["review"]["list"][0]["path"], json!(worktree));
    let mut forged = reviewed["review"].clone();
    forged["list"][0]["path"] = json!(daemon.root.path());
    for stale in [Value::Null, active["review"].clone(), trees, forged] {
        assert!(
            original
                .request(&machine, "worktrees.clean", json!({"review":stale}))
                .await
                .is_err()
        );
        assert!(worktree.join("tracked").exists());
    }
    let clean = original
        .request(
            &machine,
            "worktrees.clean",
            json!({"review":reviewed["review"]}),
        )
        .await?;
    assert_eq!(clean["removed"], json!([worktree]));
    assert!(!worktree.exists());
    original
        .request(&machine, "sessions.restart", json!({"id":shell.session}))
        .await?;
    assert!(worktree.join("tracked").exists());
    original
        .request(&machine, "sessions.kill", json!({"id":shell.session}))
        .await?;
    original.close();
    daemon.stop().await
}

#[tokio::test]
async fn headless_recovery_without_a_script_or_with_a_broken_or_disabled_host() -> Result<()> {
    for mode in [Mode::Disabled, Mode::Missing, Mode::Broken, Mode::NoRune] {
        baseline(mode).await.with_context(|| format!("{mode:?}"))?;
    }
    Ok(())
}

#[tokio::test]
async fn hub_credentials_routes_and_terminal_subscriptions_stay_scoped() -> Result<()> {
    let owner = Daemon::start(Mode::NoRune).await?;
    let worker = Daemon::start(Mode::Missing).await?;
    worker.cli(&["add", "-n", "demo"]).await?;
    worker.cli(&["new", "-a", "fake", "initial"]).await?;
    worker.cli(&["shell"]).await?;

    let ui = owner.client().await?;
    let local = ui.direct();
    let remote = ui.via("remote");
    ui.request(
        &local,
        "hub.configure",
        json!({"enabled":true, "organization":"fixture"}),
    )
    .await?;
    let invite = ui
        .request(&local, "hub.invite", json!({"name":"member"}))
        .await?;
    let url = owner.ctx.url.as_deref().unwrap();
    // Membership grants access to the Hub's HTTP API, never an owner socket.
    for credential in [None, Some("bad-token"), invite.as_str()] {
        let unauthorized = SaturnClient::new(url, credential, false)?;
        assert!(unauthorized.connect().await.is_err());
    }
    ui.request(
        &local,
        "machines.add",
        json!({
            "name":"remote", "url":worker.ctx.url, "token":worker.ctx.token
        }),
    )
    .await?;
    ui.wait_ready(&remote).await?;
    let chat = session(&ui, &remote, "agent");
    let shell = session(&ui, &remote, "shell");
    assert!(ui.state(&local).unwrap().sessions.is_empty());
    assert_eq!(
        ui.state(&local).unwrap().hello.unwrap().machine,
        ui.state(&remote).unwrap().hello.unwrap().machine
    );
    for method in [
        "machines.list",
        "rune.status",
        "packages.list",
        "storage.list",
        "sessions.kill",
    ] {
        let error = ui
            .request(&remote, method, json!({"id":chat.session}))
            .await
            .unwrap_err();
        assert!(
            matches!(error, ClientError::Rejected(ref message) if message.contains("unavailable")),
            "{method}: {error}"
        );
    }

    // Exercise the server guard independently of the SDK's own method checks.
    let foreign = SaturnClient::new(url, owner.ctx.token.as_deref(), false)?;
    foreign.connect().await?;
    let _subscription = foreign.call("hub.environments", json!({})).await?;
    let (published, mut bytes) = tokio::sync::mpsc::channel::<()>(1);
    let _unsubscribe = foreign.on("hub.pty.data", move |_| {
        let _ = published.try_send(());
    });
    let packet = |method: &str| json!({"name":"remote", "method":method, "params":{"id":shell.session,"data":"wrong\r"}});
    assert!(
        foreign
            .call("hub.pty", packet("sessions.kill"))
            .await
            .is_err()
    );
    ui.attach(&shell, 80, 24).await?;
    assert!(foreign.call("hub.pty", packet("pty.input")).await.is_err());
    ui.resize(&shell, 90, 29).await?;
    ui.input(
        &shell,
        "proof=$((6 * 7)); printf 'proof:%s\\n' \"$proof\"\r",
    )
    .await?;
    until(&ui, "relayed shell", || {
        shell_output(&ui, &shell, "proof:42")
    })
    .await?;

    ui.open_chat(&chat).await?;
    until(&ui, "worker history", || has(&ui, &chat, "started")).await?;
    let phone = Pairing::new(url, owner.ctx.token.as_deref().unwrap(), None)?;
    let member = Pairing::new(url, invite.as_str().unwrap(), None)?;
    assert!(member.notifications(None, false).await.is_err());
    let mut feed = phone.notifications(None, false).await?;
    let initial = timeout(LIMIT, feed.next_batch()).await??;
    ui.send(&chat, "need approval").await?;
    let cursor = timeout(LIMIT, async {
        loop {
            let batch = feed.next_batch().await?;
            if let Some(note) = batch
                .notes
                .iter()
                .find(|n| n.kind == NotificationKind::Approval)
            {
                assert_eq!(note.session, chat.session);
                assert_eq!(note.environment.as_deref(), Some("remote"));
                assert_eq!(note.title, "Saturn");
                assert!(!note.body.contains("preview"));
                return Ok::<_, anyhow::Error>(batch.cursor);
            }
        }
    })
    .await??;
    assert!(cursor.seq > initial.cursor.seq);
    drop(feed);
    let mut resumed = phone.notifications(Some(cursor.clone()), false).await?;
    let catchup = timeout(LIMIT, resumed.next_batch()).await??;
    assert_eq!(catchup.cursor, cursor);
    assert!(catchup.notes.is_empty());
    drop(resumed);
    until(&ui, "relayed approval", || ui.pending(&chat).len() == 1).await?;
    let pending = ui.pending(&chat).remove(0);
    ui.close();
    ui.connect().await?;
    ui.wait_ready(&remote).await?;
    assert_eq!(
        ui.approve(&pending, Decision::Allow).await,
        Err(ClientError::Stale)
    );
    let pending = ui.pending(&chat);
    assert_eq!(pending.len(), 1);
    ui.approve(&pending[0], Decision::Allow).await?;
    until(&ui, "approved worker history", || {
        has(&ui, &chat, "approved")
    })
    .await?;
    assert_eq!(worker.count("decision"), 1);
    assert_eq!(worker.count("chat"), 1);
    assert_eq!(owner.count("chat"), 0);

    until(&ui, "remote reattachment", || {
        ui.terminal(&shell).is_some_and(|t| t.attached)
    })
    .await?;
    ui.input(&shell, "printf 'retained:%s\\n' \"$proof\"\r")
        .await?;
    until(&ui, "surviving remote shell", || {
        shell_output(&ui, &shell, "retained:42")
    })
    .await?;
    ui.detach(&shell).await?;
    foreign.call("hello", json!({})).await?;
    assert!(bytes.try_recv().is_err());
    foreign.close();

    ui.request(
        &local,
        "hub.configure",
        json!({"enabled":false, "organization":"fixture"}),
    )
    .await?;
    until(&ui, "route removal", || ui.state(&remote).is_none()).await?;
    assert_eq!(
        ui.send(&chat, "do not fall back").await,
        Err(ClientError::Offline)
    );
    assert_eq!(ui.state(&local).unwrap().connection, Connection::Ready);
    ui.close();
    owner.stop().await?;
    worker.stop().await
}
