//! Run the actual mobile widget tree against a disposable saturnd, its
//! bundled providers and a local stream-json process. No phone is needed.
use super::*;
mod design;
use crate::tools::{Kind, Screen};
use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
};

struct Home(PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Server {
    process: Child,
    home: Home,
}
impl Drop for Server {
    fn drop(&mut self) {
        drop(self.process.stdin.take());
        for _ in 0..100 {
            if self.process.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Server {
    fn start() -> (Self, String) {
        let binary = std::env::var_os("SATURN_TEST_DAEMON")
            .map(PathBuf::from)
            .expect("Set SATURN_TEST_DAEMON to the local saturnd binary")
            .canonicalize()
            .unwrap();
        let temp = std::env::temp_dir().join(format!("saturn-mobile-{}", uuid::Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&temp).unwrap();
        let home = Home(temp);
        fs::create_dir(home.0.join("config")).unwrap();
        fs::create_dir_all(home.0.join("claude/projects/demo")).unwrap();
        fs::write(home.0.join("events"), "").unwrap();
        let agent = home.0.join("fake");
        fs::write(
            &agent,
            include_str!("../../../../crates/saturn-client/fixtures/mobile-agent.sh"),
        )
        .unwrap();
        fs::set_permissions(&agent, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(home.0.join("config/config.toml"),format!(
            "[daemon]\nshell='/bin/sh'\nname='fixture'\n[agents.fake]\nrun='{} --model {{model}} {{prompt}}'\nchat='claude'\n[rune]\nenabled=true\n[worktrees]\ncleanup=false\n",agent.display())).unwrap();
        let process = Command::new(binary)
            .env_clear()
            .env("SATURN_HOME", &home.0)
            .env("HOME", &home.0)
            .env("CLAUDE_CONFIG_DIR", home.0.join("claude"))
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("SHELL", "/bin/sh")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("SATURN_ENV_PROBE", "1")
            .env("TOKIO_WORKER_THREADS", "2")
            .current_dir(&home.0)
            .args(["--host", "127.0.0.1", "--port", "0", "--desktop-child"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut server = Self { process, home };
        let stdout = server.process.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut lines = BufReader::new(stdout).lines();
            if let Some(Ok(line)) = lines.next() {
                let _ = tx.send(line);
            }
            for line in lines {
                if line.is_err() {
                    break;
                }
            }
        });
        let line = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let address = line.split_once(" listening on ").unwrap().1;
        assert!(address.starts_with("127.0.0.1:"));
        let token = fs::read_to_string(server.home.0.join("state/token")).unwrap();
        let url = format!(
            "saturn://pair?url=ws://{address}&name=fixture&token={}",
            token.trim()
        );
        (server, url)
    }
    fn count(&self, event: &str) -> usize {
        fs::read_to_string(self.home.0.join("events"))
            .unwrap()
            .lines()
            .filter(|s| s.split_whitespace().next() == Some(event))
            .count()
    }
}

async fn loaded(rt: &mut Runtime<State>) {
    wait(rt, "response from saturnd", |rt| {
        rt.state.tools.job.is_none()
    })
    .await;
    assert_eq!(rt.state.tools.error, None);
}

fn reply(rt: &Runtime<State>, text: &str) -> bool {
    let s = &rt.state;
    s.active()
        .and_then(|target| s.current()?.chats.get(&target.session))
        .is_some_and(|chat| {
            !chat.busy
                && chat
                    .items
                    .iter()
                    .any(|item| item.kind == "assistant" && item.content().trim() == text)
        })
}

#[tokio::test]
#[ignore = "Uses a local saturnd binary selected by SATURN_TEST_DAEMON"]
async fn mobile_widget_tree_against_saturnd() {
    let (server, url) = Server::start();
    let mut rt = app().headless_runtime((420., 1100.), Env::new(true, 1.));
    wait(&mut rt, "private pairing", |rt| {
        rt.find("pair-input").is_some()
    })
    .await;
    rt.update(move |s, _| s.open_url(&url));
    frame(&mut rt);
    tap(&mut rt, "confirm-pair");
    wait(&mut rt, "daemon connection", |rt| {
        rt.state
            .current()
            .is_some_and(|m| m.connection == Connection::Ready)
    })
    .await;
    tap(&mut rt, "workspace");
    tap(&mut rt, "go-tasks");
    loaded(&mut rt).await;
    rt.update(|s, _| {
        s.edit_form(Kind::Project, Value::Null);
        s.tools.form.as_mut().unwrap().set("name", "Test project");
        s.save_form(false);
    });
    loaded(&mut rt).await;
    wait(&mut rt, "new project", |rt| {
        rt.state
            .current()
            .unwrap()
            .projects
            .values()
            .any(|p| p.name == "Test project")
    })
    .await;
    tap(&mut rt, "board-new");
    rt.update(|s, _| {
        let form = s.tools.form.as_mut().unwrap();
        form.set("title", "Implementering");
        form.set("subtasks", "Skriv test\nKør test");
        form.set("labels", "test,release");
        s.save_form(false);
    });
    loaded(&mut rt).await;
    assert!(rt.a11y_json().contains("Implementering"));
    rt.update(|s, _| {
        let task = s
            .tools
            .data
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["title"] == "Implementering")
            .unwrap()
            .clone();
        s.edit_form(Kind::Task, task);
        s.tools.form.as_mut().unwrap().set("title", "Færdig opgave");
        s.save_form(false);
    });
    loaded(&mut rt).await;
    assert!(rt.a11y_json().contains("Færdig opgave"));
    rt.update(|s, _| {
        s.navigate(Screen::Bots);
    });
    loaded(&mut rt).await;
    rt.update(|s, _| {
        s.edit_form(Kind::Bot, Value::Null);
        let form = s.tools.form.as_mut().unwrap();
        form.set("name", "Mobile bot");
        form.set("agent", "fake");
        form.set("instructions", "Prepare the project.");
        s.save_form(false);
    });
    loaded(&mut rt).await;
    assert!(rt.a11y_json().contains("Mobile bot"));
    rt.update(|s, _| {
        s.new_chat();
        assert!(!s.new.project.is_empty());
        s.new.agent = "fake".into();
        s.new.model = TextEdit::new("small");
        s.new.prompt = TextEdit::new("initial");
    });
    frame(&mut rt);
    tap(&mut rt, "start");
    wait(&mut rt, "agent startup", |rt| reply(rt, "started")).await;
    rt.update(|s, _| s.composer = TextEdit::new("need approval"));
    frame(&mut rt);
    tap(&mut rt, "send");
    wait(&mut rt, "approval", |rt| rt.find("allow").is_some()).await;
    assert_eq!(server.count("permission"), 1);
    let stale = rt.state.response.as_ref().unwrap().prompt.clone();
    rt.update(|s, _| {
        s.connectivity(true, false);
        s.composer = TextEdit::new("dansk æøå");
        s.draft_changed();
    });
    frame(&mut rt);
    assert_eq!(server.count("decision"), 0);
    rt.update(|s, _| s.connectivity(false, false));
    wait(&mut rt, "new approval handle", |rt| {
        rt.find("allow").is_some()
    })
    .await;
    assert_ne!(rt.state.response.as_ref().unwrap().prompt, stale);
    tap(&mut rt, "allow");
    wait(&mut rt, "approved reply", |rt| reply(rt, "approved")).await;
    assert_eq!(server.count("decision"), 1);
    assert_eq!(rt.state.composer.text, "dansk æøå");
    rt.update(|s, _| s.composer = TextEdit::new("keep working"));
    frame(&mut rt);
    tap(&mut rt, "send");
    wait(&mut rt, "partial reply", |rt| {
        rt.a11y_json().contains("partial reply") && rt.find("interrupt").is_some()
    })
    .await;
    rt.update(|s, _| s.composer = TextEdit::new("continue here"));
    frame(&mut rt);
    tap(&mut rt, "queue-add");
    tap(&mut rt, "interrupt");
    wait(&mut rt, "queued message", |rt| reply(rt, "continued")).await;
    assert_eq!(server.count("continuation"), 1);
    assert_eq!(server.count("interrupt"), 1);
    assert_eq!(server.count("decision"), 1);
    design::exercise(&mut rt).await;
    rt.update(|s, _| s.connectivity(true, false));
}
