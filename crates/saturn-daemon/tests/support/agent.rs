//! A real local daemon and a deterministic, credential-free agent process.
use anyhow::Result;
use saturn_base::{
    git::git,
    paths::{Paths, ensure_dirs},
    token::read_token,
};
use saturn_cli::client::SaturnClient;
use saturn_daemon::server::{Daemon, start_daemon};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};
pub struct Fixture {
    _root: tempfile::TempDir,
    pub paths: Paths,
    pub repo: PathBuf,
    pub events: PathBuf,
    pub block: PathBuf,
}

impl Fixture {
    pub fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let path = root.path();
        let paths = Paths {
            config: path.join("config"),
            state: path.join("state"),
            data: path.join("data"),
        };
        ensure_dirs(&paths)?;
        let repo = path.join("demo");
        let events = path.join("events");
        let block = path.join("block");
        fs::create_dir(&repo)?;
        fs::write(&events, "")?;
        let cli = path.join("agent");
        fs::write(
            &cli,
            format!(
                r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"type":"control_response"'*'workflow-approval'*)
      echo decision >> '{events}'
      printf '%s\n' '{{"type":"assistant","uuid":"a1","message":{{"id":"m1","role":"assistant","content":[{{"type":"text","text":"decision received"}}]}}}}'
      printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"decision received"}}'
      ;;
    *'"type":"user"'*)
      case "$line" in
        *'Review the requested change'*) echo review >> '{events}' ;;
        *'open parent'*) : ;;
        *'permission needed'*)
          echo approval >> '{events}'
          printf '%s\n' '{{"type":"control_request","request_id":"workflow-approval","request":{{"subtype":"can_use_tool","tool_name":"Bash","input":{{"command":"echo preview"}}}}}}'
          continue
          ;;
        *'remote worker'*) echo remote >> '{events}' ;;
        *)
          echo implement >> '{events}'
          while [ -e '{block}' ]; do sleep 0.02; done
          printf 'changed\n' > tracked
          ;;
      esac
      printf '%s\n' '{{"type":"assistant","uuid":"a1","message":{{"id":"m1","role":"assistant","content":[{{"type":"text","text":"done"}}]}}}}'
      printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"done"}}'
      ;;
  esac
done
"#,
                events = events.display(),
                block = block.display()
            ),
        )?;
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700))?;
        fs::write(
            paths.config.join("config.toml"),
            format!(
                "[daemon]\nshell='/bin/sh'\n[agents.fake]\nrun='{} --model {{model}} {{prompt}}'\nchat='claude'\n",
                cli.display()
            ),
        )?;
        fs::write(
            repo.join("saturn.toml"),
            format!(
                "[tests.unit]\nrun='echo test >> {events}'\n[tests.lint]\nrun='echo lint >> {events}'\n",
                events = events.display()
            ),
        )?;
        fs::write(repo.join("tracked"), "base\n")?;
        let cwd = repo.to_str().unwrap();
        git(cwd, &["init", "-b", "main"])?;
        git(cwd, &["add", "tracked", "saturn.toml"])?;
        git(
            cwd,
            &[
                "-c",
                "user.name=Demo",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgSign=false",
                "commit",
                "-m",
                "fixture",
            ],
        )?;
        Ok(Self {
            _root: root,
            paths,
            repo,
            events,
            block,
        })
    }

    pub async fn connect(&self, port: u16) -> Result<SaturnClient> {
        let c = SaturnClient::new(
            &format!("ws://127.0.0.1:{port}"),
            read_token(&self.paths).as_deref(),
            false,
        )?;
        c.connect().await?;
        Ok(c)
    }

    pub async fn open(&self) -> Result<(Daemon, SaturnClient, Value)> {
        let daemon = start_daemon(self.paths.clone(), "127.0.0.1", 0).await?;
        let c = self.connect(daemon.port).await?;
        let project = c
            .call("projects.add", json!({"paths":[self.repo],"name":"Demo"}))
            .await?;
        let session = c
            .call(
                "compose.start",
                json!({"projectId":project["id"],"agent":"fake","model":"small",
            "access":"ask","view":"chat","prompt":"open parent"}),
            )
            .await?;
        Ok((daemon, c, session))
    }

    pub fn history(&self) -> String {
        fs::read_to_string(&self.events).unwrap()
    }
}

pub async fn package(c: &SaturnClient, op: &str, id: &str) -> Result<Value> {
    let mut args = json!({"op":op,"id":id,"editable":op=="install"});
    let preview = c.call("packages.preview", args.clone()).await?;
    args["approval"] = preview["approval"].clone();
    c.call("packages.apply", args).await
}
