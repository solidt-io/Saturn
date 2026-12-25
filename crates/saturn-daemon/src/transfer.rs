//! Git worktree handoff. No branch, tag or index is changed on the source.
//! A short-lived anonymous file holds each pack. Only opaque handles cross the RPC boundary.
use crate::core::Core;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, Write},
    path::Path,
    process::{Command, Stdio},
    sync::{LazyLock, Mutex},
    time::Duration,
};

const CHUNK: usize = 3 * 1024 * 1024;
const MAX: u64 = 512 * 1024 * 1024;
struct Pack {
    file: File,
    incoming: bool,
}
static PACKS: LazyLock<Mutex<HashMap<String, Pack>>> = LazyLock::new(Default::default);

fn keep(file: File, incoming: bool) -> Result<String> {
    let key = uuid::Uuid::new_v4().to_string();
    let mut store = PACKS.lock().unwrap();
    ensure!(store.len() < 12, "Too many concurrent transfers");
    store.insert(key.clone(), Pack { file, incoming });
    let expires = key.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1800)).await;
        PACKS.lock().unwrap().remove(&expires);
    });
    Ok(key)
}

fn git(dir: &str) -> Command {
    let mut c = Command::new("git");
    c.current_dir(dir)
        .args([
            "--no-replace-objects",
            "--no-lazy-fetch",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    c
}
fn run(c: &mut Command) -> Result<String> {
    let out = c.output()?;
    ensure!(
        out.status.success(),
        "Git transfer: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_owned())
}
fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn snapshot(dir: &str, have: &[String]) -> Result<Value> {
    let head = run(git(dir).args(["rev-parse", "--verify", "HEAD^{commit}"]))?;
    let temp = tempfile::tempdir()?;
    let index = temp.path().join("index");
    let original =
        run(git(dir).args(["rev-parse", "--path-format=absolute", "--git-path", "index"]))?;
    if Path::new(&original).exists() {
        std::fs::copy(original, &index)?;
    }
    let staged = || {
        let mut c = git(dir);
        c.env("GIT_INDEX_FILE", &index);
        c
    };
    ensure!(
        run(staged().args(["ls-files", "-u"]))?.is_empty(),
        "Resolve merge conflicts before sending"
    );
    run(staged().args(["add", "-A", "--", ":/"]))?;
    ensure!(
        run(staged().args(["diff", "--ignore-submodules=none", "--name-only"]))?.is_empty(),
        "Changes detected during snapshot or dirty submodule. Finish writes and retry."
    );
    let tree = run(staged().arg("write-tree"))?;
    let dirty = tree != run(git(dir).args(["rev-parse", &format!("{head}^{{tree}}")]))?;
    let tip = if dirty {
        run(git(dir)
            .env("GIT_AUTHOR_NAME", "Saturn")
            .env("GIT_AUTHOR_EMAIL", "sync@saturn.local")
            .env("GIT_COMMITTER_NAME", "Saturn")
            .env("GIT_COMMITTER_EMAIL", "sync@saturn.local")
            .args([
                "commit-tree",
                &tree,
                "-p",
                &head,
                "-m",
                "Saturn sync: work in progress",
            ]))?
    } else {
        head.clone()
    };
    let history = run(git(dir).args(["rev-list", "-n", "2048", &head]))?;
    let common = history
        .lines()
        .find(|line| have.iter().any(|id| id == line));
    let diff = run(git(dir).args([
        "diff",
        "--name-status",
        "--no-renames",
        common.unwrap_or(&head),
        &tip,
        "--",
    ]))?;
    let files: Vec<_> = diff.lines().collect();
    let mut pack = tempfile::tempfile()?;
    let mut command = git(dir);
    command
        .args(["pack-objects", "--stdout", "--revs", "--quiet"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn()?;
    let result = (|| -> Result<u64> {
        let mut input = child.stdin.take().unwrap();
        writeln!(input, "{tip}")?;
        if let Some(base) = common {
            writeln!(input, "^{base}")?;
        }
        drop(input);
        let size = std::io::copy(&mut child.stdout.take().unwrap().take(MAX + 1), &mut pack)?;
        ensure!(
            size <= MAX,
            "Git pack exceeds 512 MiB. Sync the repository first."
        );
        Ok(size)
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let size = result?;
    ensure!(status.success(), "Could not package Git objects");
    ensure!(
        run(git(dir).args(["rev-parse", "HEAD"]))? == head,
        "Source branch moved. Prepare again."
    );
    let token = keep(pack, false)?;
    Ok(
        json!({"token":token,"size":size,"tip":tip,"dirty":dirty,"common":common,"count":files.len(),"files":files.iter().take(500).collect::<Vec<_>>()}),
    )
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Request {
    Have {
        project: String,
        repo: String,
        branch: String,
    },
    Prepare {
        id: String,
        have: Vec<String>,
    },
    Begin,
    Read {
        token: String,
        offset: u64,
    },
    Append {
        token: String,
        offset: u64,
        data: String,
    },
    Import {
        token: String,
        project: String,
        repo: String,
        tip: String,
    },
    Drop {
        token: String,
    },
}

pub fn handle(core: &Core, params: Value) -> Result<Value> {
    let repo_path = |project: &str, repo: &str| -> Result<String> {
        Ok(core.repo_path(&core.project(project)?, Some(repo))?.path)
    };
    match serde_json::from_value(params)? {
        Request::Have {
            project,
            repo,
            branch,
        } => {
            let path = repo_path(&project, &repo)?;
            let commits = run(git(&path).args([
                "rev-list",
                "-n",
                "2048",
                "--end-of-options",
                &branch,
                "--",
            ]))?;
            Ok(json!(commits.lines().collect::<Vec<_>>()))
        }
        Request::Prepare { id, have } => {
            ensure!(
                have.len() <= 2048 && have.iter().all(|s| oid(s)),
                "Invalid destination history"
            );
            let s = core.session(&id)?;
            let repo = repo_path(&s.project_id, &s.repo)?;
            let common = |dir: &str| -> Result<_> {
                Ok(std::fs::canonicalize(run(git(dir).args([
                    "rev-parse",
                    "--path-format=absolute",
                    "--git-common-dir",
                ]))?)?)
            };
            ensure!(
                common(&s.cwd)? == common(&repo)?,
                "Session is outside its original repository"
            );
            snapshot(&s.cwd, &have)
        }
        Request::Begin => Ok(json!(keep(tempfile::tempfile()?, true)?)),
        Request::Read { token, offset } => {
            let mut store = PACKS.lock().unwrap();
            let pack = store.get_mut(&token).context("Snapshot expired")?;
            ensure!(
                !pack.incoming && offset < pack.file.metadata()?.len(),
                "Invalid snapshot offset"
            );
            pack.file.seek(std::io::SeekFrom::Start(offset))?;
            let mut bytes = Vec::new();
            (&pack.file).take(CHUNK as u64).read_to_end(&mut bytes)?;
            Ok(json!({"data":STANDARD.encode(&bytes),"size":bytes.len()}))
        }
        Request::Append {
            token,
            offset,
            data,
        } => {
            let bytes = STANDARD.decode(data)?;
            let mut store = PACKS.lock().unwrap();
            let pack = store.get_mut(&token).context("Transfer expired")?;
            ensure!(
                pack.incoming
                    && offset == pack.file.metadata()?.len()
                    && bytes.len() <= CHUNK
                    && offset + bytes.len() as u64 <= MAX,
                "Invalid transfer chunk"
            );
            pack.file.write_all(&bytes)?;
            Ok(json!(true))
        }
        Request::Import {
            token,
            project,
            repo,
            tip,
        } => {
            ensure!(oid(&tip), "Invalid commit");
            let path = repo_path(&project, &repo)?;
            let mut pack = PACKS
                .lock()
                .unwrap()
                .remove(&token)
                .context("Transfer expired")?;
            ensure!(pack.incoming, "Expected an incoming pack");
            pack.file.rewind()?;
            run(git(&path)
                .args(["index-pack", "--stdin", "--strict"])
                .stdin(pack.file))?;
            ensure!(
                run(git(&path).args(["rev-parse", "--verify", &format!("{tip}^{{commit}}")]))?
                    == tip,
                "Missing sync commit"
            );
            Ok(json!(true))
        }
        Request::Drop { token } => {
            PACKS.lock().unwrap().remove(&token);
            Ok(json!(true))
        }
    }
}
