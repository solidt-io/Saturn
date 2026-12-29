//! The chat parts of the daemon tests, run against the fake agents with the hub driving them.

use std::collections::{BTreeMap, HashMap};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use saturn_base::images::{ImageStore, StoredImage, decode_b64};
use saturn_base::protocol::{
    Access, ApprovalDecision, ChatAnswers, ChatDriver, ChatItem, ChatState, Effort, Session,
    SessionKind, SessionStatus, SessionView, Tone,
};
use saturn_chat::detect::{detect_agent, session_procs};
use saturn_chat::{AgentOpts, ChatEvent, ChatHub, HubHost, McpServer, Prompt, resume_argv};

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

struct Env {
    root: PathBuf,
    claude: PathBuf,
    acp: PathBuf,
    codex: PathBuf,
    pi: PathBuf,
    /// Codexes with the shared app-server, each listening on its own socket.
    codex_daemon: PathBuf,
    codex_linked: PathBuf,
}

/// The scripts are all written here, since one written while another test forks can be "text file busy" when it is run.
/// One config dir for the whole binary: the hub reads Claude's transcripts from CLAUDE_CONFIG_DIR, so it is set once, before any test starts an agent.
fn env() -> &'static Env {
    static ENV: OnceLock<Env> = OnceLock::new();
    ENV.get_or_init(|| {
        let root = tempfile::Builder::new()
            .prefix("saturn-chat-")
            .tempdir()
            .unwrap()
            .keep();
        let home = root.join("claude");
        std::fs::create_dir_all(&home).unwrap();
        // SAFETY: set inside get_or_init, which every test calls before it starts anything; no other thread reads the environment yet.
        unsafe { std::env::set_var("CLAUDE_CONFIG_DIR", &home) };
        // Pi's MCP extension is written to Saturn's state dir.
        // SAFETY: as above.
        unsafe { std::env::set_var("SATURN_HOME", root.join("saturn")) };
        let fakes = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
        let wrap = |name: &str, script: &Path, vars: &str| {
            let p = root.join(name);
            std::fs::write(
                &p,
                format!("#!/bin/sh\n{vars}exec bun {} \"$@\"\n", script.display()),
            )
            .unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        let codex_fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-codex.mjs");
        let threads = root.join("codex-threads");
        let pi_fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-pi.mjs");
        let pi_dir = root.join("pi-sessions");
        let daemon = |name: &str, sock: &str| {
            wrap(
                name,
                &codex_fake,
                &format!(
                    "export FAKE_CODEX_DIR={}\nexport FAKE_CODEX_SOCKET={}\n",
                    threads.display(),
                    root.join(sock).display()
                ),
            )
        };
        Env {
            codex_daemon: daemon("bin-codex-daemon", "codex.sock"),
            codex_linked: daemon("bin-codex-linked", "codex-linked.sock"),
            pi: wrap(
                "bin-pi",
                &pi_fake,
                &format!("export FAKE_PI_DIR={}\n", pi_dir.display()),
            ),
            claude: wrap("bin-claude", &fakes.join("fake-claude.mjs"), ""),
            acp: wrap("bin-acp", &fakes.join("fake-acp.mjs"), ""),
            codex: wrap(
                "bin-codex",
                &codex_fake,
                &format!("export FAKE_CODEX_DIR={}\n", threads.display()),
            ),
            root,
        }
    })
}

fn session(id: &str, driver: ChatDriver, cwd: &Path, model: Option<&str>) -> Session {
    Session {
        id: id.into(),
        project_id: "p".into(),
        repo: "r".into(),
        branch: None,
        cwd: cwd.to_string_lossy().into_owned(),
        kind: SessionKind::Agent,
        agent: Some(driver.as_str().into()),
        model: model.map(String::from),
        command: Vec::new(),
        title: id.into(),
        title_locked: false,
        status: SessionStatus::Running,
        exit_code: None,
        archived: false,
        created_at: 0,
        last_activity: 0,
        prompt: None,
        settled_at: None,
        summary_path: None,
        view: SessionView::Chat,
        driver: Some(driver),
        ref_: None,
        access: Access::Ask,
        parent_id: None,
        model_label: None,
        refs: BTreeMap::new(),
        effort: None,
    }
}

type OptsMap = Arc<Mutex<HashMap<String, AgentOpts>>>;

struct Harness {
    hub: ChatHub,
    images: ImageStore,
    opts: OptsMap,
    refs: Arc<Mutex<HashMap<String, String>>>,
    deltas: Arc<Mutex<HashMap<String, String>>>,
    cwd: tempfile::TempDir,
}

impl Harness {
    fn new() -> Self {
        Self::with_history(|_| None)
    }

    fn with_history(
        history: impl Fn(&str) -> Option<saturn_chat::log::Handoff> + Send + Sync + 'static,
    ) -> Self {
        let e = env();
        let opts: OptsMap = Arc::default();
        let refs: Arc<Mutex<HashMap<String, String>>> = Arc::default();
        let deltas: Arc<Mutex<HashMap<String, String>>> = Arc::default();
        let images = ImageStore::new(tempfile::tempdir_in(&e.root).unwrap().keep().join("images"));
        let (r, d) = (refs.clone(), deltas.clone());
        let emit = Arc::new(move |ev: ChatEvent| match ev {
            ChatEvent::Ref { session_id, ref_ } => {
                r.lock().unwrap().insert(session_id, ref_);
            }
            ChatEvent::Delta {
                session_id, text, ..
            } => {
                d.lock()
                    .unwrap()
                    .entry(session_id)
                    .or_default()
                    .push_str(&text);
            }
            _ => {}
        });
        let o = opts.clone();
        let host = HubHost {
            handoff: Arc::new(history),
            emit,
            opts: Arc::new(move |s: &Session| {
                o.lock().unwrap().get(&s.id).cloned().unwrap_or_default()
            }),
            images: images.clone(),
            saved: e.root.join("saved"),
        };
        Self {
            hub: ChatHub::new(host),
            images,
            opts,
            refs,
            deltas,
            cwd: tempfile::tempdir_in(&e.root).unwrap(),
        }
    }

    fn add(&self, id: &str, driver: ChatDriver, model: Option<&str>, o: AgentOpts) -> Session {
        let cwd = self.cwd.path().to_string_lossy().into_owned();
        self.opts.lock().unwrap().insert(
            id.into(),
            AgentOpts {
                cwd,
                model: model.map(String::from),
                ..o
            },
        );
        session(id, driver, self.cwd.path(), model)
    }

    /// The session as the daemon would have it, with the ref the agent reported.
    fn current(&self, s: &Session) -> Session {
        Session {
            ref_: self
                .refs
                .lock()
                .unwrap()
                .get(&s.id)
                .cloned()
                .or(s.ref_.clone()),
            ..s.clone()
        }
    }

    async fn until(&self, s: &Session, what: &str, f: impl Fn(&ChatState) -> bool) -> ChatState {
        for _ in 0..200 {
            let st = self.hub.state(&self.current(s));
            if st.ready && f(&st) {
                return st;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "timed out waiting for {what}: {:?}",
            self.hub.state(&self.current(s))
        );
    }

    async fn idle(&self, s: &Session, n: usize) -> ChatState {
        self.until(s, &format!("{n} items and idle"), |st| {
            !st.busy && st.items.len() >= n
        })
        .await
    }

    async fn asked(&self, s: &Session) -> ChatState {
        self.until(s, "an approval", |st| !st.approvals.is_empty())
            .await
    }

    fn png(&self) -> StoredImage {
        self.images.put("image/png", &decode_b64(PNG)).unwrap()
    }
}

fn texts(st: &ChatState) -> Vec<String> {
    st.items
        .iter()
        .map(|i| match i {
            ChatItem::User { text, .. }
            | ChatItem::Assistant { text, .. }
            | ChatItem::Reasoning { text, .. }
            | ChatItem::Notice { text, .. } => text.clone(),
            ChatItem::Tool { status, .. } => format!(
                "tool:{}",
                serde_json::to_value(status).unwrap().as_str().unwrap()
            ),
        })
        .collect()
}

fn users(st: &ChatState) -> Vec<(String, Option<Vec<String>>)> {
    st.items
        .iter()
        .filter_map(|i| match i {
            ChatItem::User { text, images, .. } => Some((text.clone(), images.clone())),
            _ => None,
        })
        .collect()
}

fn claude_opts() -> AgentOpts {
    AgentOpts {
        bin: env().claude.to_string_lossy().into_owned(),
        label: Some("fake".into()),
        ..Default::default()
    }
}

fn acp_opts(images: bool) -> AgentOpts {
    let mut args = vec!["--acp".to_string()];
    if images {
        args.push("--images".into());
    }
    let mcp = McpServer {
        name: "saturn".into(),
        command: "/bin/true".into(),
        args: Vec::new(),
        env: BTreeMap::new(),
    };
    AgentOpts {
        bin: env().acp.to_string_lossy().into_owned(),
        args,
        label: Some("acpfake".into()),
        mcp: Some(mcp),
        ..Default::default()
    }
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_with_claude_asks_before_tools_and_reloads_from_its_transcript() {
    let h = Harness::new();
    let s = h.add("c1", ChatDriver::Claude, Some("m"), claude_opts());
    h.hub.send(&s, "hello").unwrap();
    let st = h.idle(&s, 2).await;
    let kinds: Vec<String> = st
        .items
        .iter()
        .map(|i| {
            serde_json::to_value(i).unwrap()["kind"]
                .as_str()
                .unwrap_or("")
                .to_string()
        })
        .collect();
    assert_eq!(kinds, ["user", "assistant"]);
    assert_eq!(texts(&st), ["hello", "echo: hello"]);
    assert_eq!(
        h.deltas.lock().unwrap().get("c1").map(String::as_str),
        Some("echo: hello")
    );

    h.hub.send(&s, "use a tool").unwrap();
    let st = h.asked(&s).await;
    assert_eq!(st.approvals[0].title, "Bash: touch x");
    h.hub
        .approve("c1", &st.approvals[0].id.clone(), ApprovalDecision::Allow);
    let st = h.idle(&s, 4).await;
    assert!(matches!(st.items.last(), Some(ChatItem::Assistant { text, .. }) if text == "ran it"));

    let r = h.current(&s).ref_.unwrap();
    assert!(uuid::Uuid::parse_str(&r).is_ok(), "{r}");
    assert!(
        resume_argv(&h.current(&s), "claude", None)
            .unwrap()
            .join(" ")
            .contains(&format!("--resume {r}"))
    );

    h.hub.stop("c1").await;
    h.hub.forget("c1");
    let st = h
        .until(&s, "the transcript", |st| st.items.len() >= 4)
        .await;
    assert_eq!(texts(&st), ["hello", "echo: hello", "use a tool", "ran it"]);
    assert_eq!(
        h.hub.text(&h.current(&s)),
        "> hello\n\necho: hello\n\n> use a tool\n\nran it"
    );
    h.hub.notice(&s, "hi", Tone::Info);
    assert!(
        matches!(h.hub.state(&h.current(&s)).items.last(), Some(ChatItem::Notice { text, .. }) if text == "hi")
    );
    h.hub.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn asks_an_acp_agents_elicitation_form_as_questions() {
    let h = Harness::new();
    let s = h.add("a1", ChatDriver::Acp, Some("m2"), acp_opts(false));
    h.hub.send(&s, "a question").unwrap();
    let st = h.asked(&s).await;
    let a = &st.approvals[0];
    assert_eq!(a.title, "Which one?");
    assert_eq!(a.questions.len(), 1);
    assert!(a.questions[0].other);
    let answers = ChatAnswers::from([("pick".to_string(), vec!["Option B".to_string()])]);
    h.hub.answer("a1", &a.id.clone(), answers, &[]);
    let st = h.idle(&s, 2).await;
    assert_eq!(
        texts(&st).last().map(String::as_str),
        Some(r#"answer: {"action":"accept","content":{"pick":"b"}}"#)
    );

    h.hub.send(&s, "another question").unwrap();
    let st = h.asked(&s).await;
    h.hub
        .approve("a1", &st.approvals[0].id.clone(), ApprovalDecision::Deny);
    let st = h.idle(&s, 4).await;
    assert_eq!(
        texts(&st).last().map(String::as_str),
        Some(r#"answer: {"action":"decline"}"#)
    );
    h.hub.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_with_an_acp_agent_asks_before_tools_and_reopens_its_session() {
    let h = Harness::new();
    let s = h.add("a1", ChatDriver::Acp, Some("m2"), acp_opts(false));
    h.hub.send(&s, "hello").unwrap();
    assert_eq!(texts(&h.idle(&s, 2).await), ["hello", "echo: hello (m2)"]);

    h.hub.send(&s, "use a tool").unwrap();
    let st = h.asked(&s).await;
    assert_eq!(st.approvals[0].title, "Shell: touch x");
    h.hub
        .approve("a1", &st.approvals[0].id.clone(), ApprovalDecision::Always);
    h.idle(&s, 5).await;
    h.hub.send(&s, "which mcp").unwrap();
    let all = [
        "hello",
        "echo: hello (m2)",
        "use a tool",
        "tool:done",
        "ran it (always)",
        "which mcp",
        "mcp: saturn",
    ];
    assert_eq!(texts(&h.idle(&s, 7).await), all);

    let r = h.current(&s).ref_.unwrap();
    assert_eq!(
        resume_argv(&h.current(&s), "acp", Some("acp --resume {ref}")).unwrap(),
        ["acp", "--resume", r.as_str()]
    );
    assert!(
        resume_argv(&h.current(&s), "acp", None)
            .unwrap_err()
            .to_string()
            .contains("set resume for it in config.toml")
    );

    h.hub.stop("a1").await;
    h.hub.forget("a1");
    assert_eq!(texts(&h.idle(&s, all.len()).await), all);
    h.hub.send(&h.current(&s), "again").unwrap();
    let st = h.idle(&s, all.len() + 2).await;
    assert_eq!(
        texts(&st).last().map(String::as_str),
        Some("echo: again (m2)")
    );
    h.hub.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn sends_images_to_chat_agents_and_keeps_them_in_the_history() {
    let h = Harness::new();
    let img = h.png();
    let bytes = decode_b64(PNG).len();
    let s = h.add("i1", ChatDriver::Claude, Some("m"), claude_opts());
    h.hub
        .send(
            &s,
            Prompt {
                plan: false,
                text: "look".into(),
                images: vec![img.clone()],
            },
        )
        .unwrap();
    let st = h.idle(&s, 2).await;
    assert!(
        matches!(st.items.last(), Some(ChatItem::Assistant { text, .. }) if *text == format!("echo: look [image/png {bytes}b]"))
    );
    assert_eq!(
        users(&st),
        [("look".to_string(), Some(vec![img.id.clone()]))]
    );

    h.hub
        .send(
            &s,
            Prompt {
                plan: false,
                text: String::new(),
                images: vec![img.clone(), img.clone()],
            },
        )
        .unwrap();
    let st = h.idle(&s, 4).await;
    assert!(
        matches!(st.items.last(), Some(ChatItem::Assistant { text, .. }) if *text == format!("echo:  [image/png {bytes}b, image/png {bytes}b]"))
    );

    // Read back from Claude's transcript, where the images are inline base64.
    h.hub.stop("i1").await;
    h.hub.forget("i1");
    let st = h
        .until(&s, "the transcript", |st| st.items.len() >= 4)
        .await;
    assert_eq!(
        users(&st),
        [
            ("look".to_string(), Some(vec![img.id.clone()])),
            (String::new(), Some(vec![img.id.clone(), img.id.clone()]))
        ]
    );

    let acp = h.add("i2", ChatDriver::Acp, None, acp_opts(true));
    h.hub
        .send(
            &acp,
            Prompt {
                plan: false,
                text: "see".into(),
                images: vec![img.clone()],
            },
        )
        .unwrap();
    assert_eq!(
        texts(&h.idle(&acp, 2).await),
        ["see".to_string(), format!("echo: see [image/png {bytes}b]")]
    );
    h.hub.stop("i2").await;
    h.hub.forget("i2");
    let st = h
        .until(&acp, "the replay", |st| !users(st).is_empty() && !st.busy)
        .await;
    assert_eq!(
        users(&st),
        [("see".to_string(), Some(vec![img.id.clone()]))]
    );

    let plain = h.add("i3", ChatDriver::Acp, Some("m1"), acp_opts(false));
    h.hub
        .send(
            &plain,
            Prompt {
                plan: false,
                text: "see".into(),
                images: vec![img.clone()],
            },
        )
        .unwrap();
    let st = h
        .until(&plain, "the notice", |st| {
            !st.busy && matches!(st.items.last(), Some(ChatItem::Notice { .. }))
        })
        .await;
    assert!(
        matches!(st.items.last(), Some(ChatItem::Notice { text, tone: Tone::Error, .. }) if text.contains("does not take images"))
    );
    h.hub.shutdown();
}

async fn codex_chat(h: &Harness, s: &Session, via: &str) {
    h.hub.send(s, "hello").unwrap();
    assert_eq!(
        texts(&h.idle(s, 2).await),
        ["hello".to_string(), format!("echo: hello{via}")]
    );
    assert_eq!(
        h.deltas.lock().unwrap().get(&s.id).cloned(),
        Some(format!("echo: hello{via}"))
    );

    h.hub.send(s, "use a tool").unwrap();
    let st = h.asked(s).await;
    assert_eq!(st.approvals[0].title, "Run touch x");
    assert_eq!(st.approvals[0].detail, "touch x\n\nneeds to write");
    h.hub
        .approve(&s.id, &st.approvals[0].id.clone(), ApprovalDecision::Always);
    assert_eq!(texts(&h.idle(s, 4).await)[3], "ran it (acceptForSession)");

    h.hub.send(s, "fail").unwrap();
    let st = h
        .until(s, "the failure", |st| {
            !st.busy && matches!(st.items.last(), Some(ChatItem::Notice { .. }))
        })
        .await;
    assert!(
        matches!(st.items.last(), Some(ChatItem::Notice { text, tone: Tone::Error, .. }) if text == "boom")
    );

    h.hub.send(s, "config").unwrap();
    let st = h.idle(s, 8).await;
    let last = texts(&st).pop().unwrap();
    assert!(
        last.contains("mcp_servers.saturn.default_tools_approval_mode")
            && last.contains("shell_environment_policy.set.FOO")
            && last.ends_with("model=gpt"),
        "{last}"
    );
}

fn codex_opts(bin: &Path) -> AgentOpts {
    let mcp = McpServer {
        name: "saturn".into(),
        command: "/bin/true".into(),
        args: Vec::new(),
        env: BTreeMap::new(),
    };
    AgentOpts {
        bin: bin.to_string_lossy().into_owned(),
        label: Some("codex".into()),
        env: BTreeMap::from([("FOO".into(), "1".into())]),
        mcp: Some(mcp),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_keeps_context_out_of_live_and_replayed_user_messages() {
    let history = saturn_chat::log::Handoff::new(
        vec![ChatItem::Assistant {
            id: "original".into(),
            text: "earlier answer".into(),
        }],
        None,
        "claude",
        "codex",
        false,
    );
    let saved = serde_json::to_string(&history).unwrap();
    let h = Harness::with_history(move |_| Some(serde_json::from_str(&saved).unwrap()));
    let s = h.add(
        "switch",
        ChatDriver::Codex,
        Some("gpt"),
        codex_opts(&env().codex),
    );
    h.hub.prepare_send(&s).await.unwrap();
    h.hub.send(&s, "next").unwrap();
    let live = texts(&h.idle(&s, 3).await);
    assert_eq!(&live[..2], &["earlier answer", "next"]);
    assert!(live[2].contains("earlier answer"));
    h.hub.stop(&s.id).await;
    h.hub.forget(&s.id);
    assert_eq!(texts(&h.idle(&s, 3).await), live);
    h.hub.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_with_codex_over_a_private_app_server_and_resumes_the_thread() {
    let h = Harness::new();
    let s = h.add(
        "x1",
        ChatDriver::Codex,
        Some("gpt"),
        codex_opts(&env().codex),
    );
    codex_chat(&h, &s, "").await;
    let before = texts(&h.hub.state(&h.current(&s)));
    let r = h.current(&s).ref_.unwrap();
    assert_eq!(
        resume_argv(&h.current(&s), "codex", None).unwrap(),
        ["codex", "resume", r.as_str(), "-m", "gpt"]
    );

    h.hub.stop("x1").await;
    h.hub.forget("x1");
    // The thread is read back from the app-server, which does not keep notices.
    let kept: Vec<String> = before.into_iter().filter(|t| t != "boom").collect();
    assert_eq!(texts(&h.idle(&s, kept.len()).await), kept);
    h.hub.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn applies_codex_effort_to_turns_even_if_the_server_keeps_the_old_setting_on_resume() {
    let h = Harness::new();
    let mut opts = codex_opts(&env().codex);
    opts.effort = Some(Effort::High);
    let s = h.add("effort", ChatDriver::Codex, Some("gpt"), opts);
    for (i, (effort, label)) in [
        (Effort::High, "effort: high"),
        (Effort::Xhigh, "effort: xhigh"),
        (Effort::Persistent, "effort: persistent"),
        (Effort::Default, "effort: medium"),
    ]
    .into_iter()
    .enumerate()
    {
        h.opts.lock().unwrap().get_mut(&s.id).unwrap().effort = Some(effort);
        h.hub.send(&h.current(&s), "effort").unwrap();
        let st = h.idle(&s, (i + 1) * 2).await;
        assert_eq!(texts(&st).last().unwrap(), label);
        h.hub.stop(&s.id).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_with_codex_through_its_shared_app_server() {
    let h = Harness::new();
    let sock = env().root.join("codex.sock");
    let s = h.add(
        "x2",
        ChatDriver::Codex,
        Some("gpt"),
        codex_opts(&env().codex_daemon),
    );
    codex_chat(&h, &s, " via ws").await;
    let pid_file = PathBuf::from(format!("{}.pid", sock.display()));
    let pid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    h.hub.stop("x2").await;
    h.hub.forget("x2");
    // The fake server goes away with its last connection, so the next look starts one that resumes the thread from its files.
    for _ in 0..100 {
        if !alive(pid) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let st = h.idle(&s, 7).await;
    assert_eq!(texts(&st)[..2], ["hello", "echo: hello via ws"]);
    h.hub.stop("x2").await;
    h.hub.shutdown();
    for _ in 0..100 {
        let Ok(p) = std::fs::read_to_string(&pid_file) else {
            break;
        };
        let Ok(p) = p.trim().parse::<i32>() else {
            break;
        };
        if !alive(p) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for p in [pid].into_iter().chain(
        std::fs::read_to_string(&pid_file)
            .ok()
            .and_then(|p| p.trim().parse().ok()),
    ) {
        if alive(p) {
            // SAFETY: only the fake servers this test started.
            unsafe { libc::kill(p, libc::SIGTERM) };
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_home_that_shares_state_stays_off_the_shared_app_server() {
    let h = Harness::new();
    let (main, linked) = (h.cwd.path().join("main"), h.cwd.path().join("linked"));
    std::fs::create_dir_all(main.join("sessions")).unwrap();
    std::fs::create_dir_all(&linked).unwrap();
    std::os::unix::fs::symlink(main.join("sessions"), linked.join("sessions")).unwrap();
    let sock = env().root.join("codex-linked.sock");
    let mut opts = codex_opts(&env().codex_linked);
    opts.env
        .insert("CODEX_HOME".into(), linked.to_string_lossy().into_owned());
    let s = h.add("x3", ChatDriver::Codex, Some("gpt"), opts);
    h.hub.send(&s, "hello").unwrap();
    assert_eq!(texts(&h.idle(&s, 2).await), ["hello", "echo: hello"]);
    assert!(!sock.exists());
    h.hub.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn says_why_a_session_has_no_chat_or_terminal_command() {
    let h = Harness::new();
    let mut s = h.add("n1", ChatDriver::Claude, None, claude_opts());
    s.driver = None;
    assert_eq!(
        h.hub.send(&s, "x").unwrap_err().to_string(),
        "this agent has no chat view"
    );
    assert_eq!(
        resume_argv(&s, "x", None).unwrap_err().to_string(),
        "this session has no agent session to resume yet"
    );
    s.ref_ = Some("r".into());
    s.agent = Some("thing".into());
    assert_eq!(
        resume_argv(&s, "x", None).unwrap_err().to_string(),
        "thing has no command to open its conversation in a terminal; set resume for it in config.toml"
    );
    assert_eq!(h.hub.text(&s), "");
    assert!(!h.hub.busy("n1"));
    h.hub.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn finds_claude_started_in_a_shell_and_reads_its_conversation() {
    let h = Harness::new();
    let mut child = tokio::process::Command::new(&env().claude)
        .current_dir(h.cwd.path())
        .stdout(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap() as i32;
    let mut s = session("d1", ChatDriver::Claude, h.cwd.path(), None);
    s.view = SessionView::Terminal;
    let mut found = None;
    // The CLI registers itself before it writes its transcript.
    for _ in 0..100 {
        found = detect_agent(pid, &session_procs([pid]));
        s.ref_ = found.as_ref().map(|f| f.ref_.clone());
        if found.is_some() && !h.hub.text(&s).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let _ = child.kill().await;
    let found = found.expect("the fake CLI was not found");
    assert_eq!(
        (found.driver, found.ref_.as_str(), found.access),
        (
            ChatDriver::Claude,
            "00000000-0000-4000-8000-00000000c11",
            Access::Ask
        )
    );
    assert_eq!(h.hub.text(&s), "> hello from the cli\n\nhi there");
    assert_eq!(texts(&h.hub.state(&s)), ["hello from the cli", "hi there"]);
    h.hub.shutdown();
}

fn pi_opts() -> AgentOpts {
    AgentOpts {
        bin: env().pi.to_string_lossy().into_owned(),
        label: Some("pi".into()),
        effort: Some(Effort::High),
        mcp: Some(McpServer {
            name: "saturn".into(),
            command: "saturn".into(),
            args: vec!["mcp".into()],
            env: BTreeMap::new(),
        }),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_with_pi_asks_through_its_dialogs_and_resumes_the_session() {
    let h = Harness::new();
    let s = h.add("p1", ChatDriver::Pi, Some("local/qwen"), pi_opts());
    h.hub.send(&s, "hello").unwrap();
    let st = h.idle(&s, 4).await;
    assert_eq!(texts(&st), ["hello", "hmm", "tool:done", "echo: hello"]);
    let Some(ChatItem::Tool {
        name,
        summary,
        output,
        ..
    }) = st.items.get(2)
    else {
        panic!("{:?}", st.items)
    };
    assert_eq!(
        (name.as_str(), summary.as_str(), output.as_deref()),
        ("bash", "ls -la", Some("total 0"))
    );
    assert_eq!(
        h.deltas.lock().unwrap().get("p1").map(String::as_str),
        Some("hmmecho: hello")
    );

    h.hub.send(&h.current(&s), "model").unwrap();
    let st = h.idle(&s, 8).await;
    assert_eq!(texts(&st).last().unwrap(), "model: local/qwen high");
    h.hub.send(&h.current(&s), "mcp").unwrap();
    let st = h.idle(&s, 12).await;
    assert_eq!(texts(&st).last().unwrap(), "mcp: saturn");

    h.hub.send(&h.current(&s), "ask").unwrap();
    let st = h.asked(&s).await;
    let a = &st.approvals[0];
    assert_eq!(
        (a.title.as_str(), a.detail.as_str()),
        ("Allow bash?", "rm -rf build")
    );
    assert_eq!(
        a.questions[0]
            .options
            .iter()
            .map(|o| o.label.as_str())
            .collect::<Vec<_>>(),
        ["Approve", "Deny"]
    );
    let answers = ChatAnswers::from([("value".to_string(), vec!["Approve".to_string()])]);
    h.hub.answer("p1", &a.id.clone(), answers, &[]);
    let st = h.idle(&s, 16).await;
    assert!(st.approvals.is_empty());
    assert_eq!(texts(&st).last().unwrap(), "chose Approve");

    let r = h.current(&s).ref_.unwrap();
    let argv = resume_argv(&h.current(&s), "pi", None).unwrap();
    assert_eq!(
        &argv[..6],
        ["pi", "--session", r.as_str(), "--model", "local/qwen", "-e"]
    );
    assert!(argv[6].ends_with("pi-saturn.js"));
    assert_eq!(&argv[7..], ["--saturn-access", "ask"]);
    let before = texts(&st);
    h.hub.stop("p1").await;
    h.hub.forget("p1");
    assert_eq!(texts(&h.idle(&s, before.len()).await), before);

    h.hub.send(&h.current(&s), "fail").unwrap();
    let st = h
        .until(&s, "the refusal", |st| {
            !st.busy && matches!(st.items.last(), Some(ChatItem::Notice { text, .. }) if text == "no model")
        })
        .await;
    assert_eq!(st.items.len(), before.len() + 2);
    h.hub.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn prediction_is_scoped_to_the_current_codex_turn_and_never_sent() {
    let h = Harness::new();
    let mut opts = codex_opts(&env().codex);
    opts.suggestions = true;
    let s = h.add("predict", ChatDriver::Codex, Some("gpt"), opts);
    h.hub.send(&s, "hello").unwrap();
    let st = h
        .until(&s, "prediction", |st| st.suggestion.is_some())
        .await;
    assert_eq!(st.suggestion.as_deref(), Some("Run the tests"));
    assert_eq!(users(&st), [("hello".to_string(), None)]);
    h.hub.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_uses_plan_collaboration_with_the_selected_model_and_effort() {
    let h = Harness::new();
    let mut opts = codex_opts(&env().codex);
    opts.effort = Some(Effort::High);
    opts.plan = true;
    opts.access = Access::Readonly;
    opts.mcp = None;
    let s = h.add("plan", ChatDriver::Codex, Some("gpt"), opts);
    h.hub.send(&s, "describe collaboration").unwrap();
    let state = h.idle(&s, 2).await;
    let mode: serde_json::Value = serde_json::from_str(texts(&state).last().unwrap()).unwrap();
    assert_eq!(
        mode,
        serde_json::json!({"mode":"plan","settings":{"model":"gpt","reasoning_effort":"high"}})
    );
    h.hub.shutdown();
}
