//! Read-only working tree review. Never stage files or invoke external diff drivers.
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Component, Path};
use std::process::{Command, Stdio};

pub(crate) fn git(cwd: &str, args: &[&str]) -> Result<String> {
    let mut child = Command::new("git")
        .current_dir(cwd)
        .args(["--no-lazy-fetch", "--literal-pathspecs"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut bytes = Vec::new();
    let limit = 512 * 1024;
    let read = child
        .stdout
        .take()
        .unwrap()
        .take(limit + 1)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > limit {
        let _ = child.kill();
    }
    let status = child.wait()?;
    read?;
    ensure!(
        bytes.len() as u64 <= limit,
        "Change preview exceeds 512 KiB"
    );
    ensure!(status.success(), "Could not read working tree changes");
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn review(cwd: &str, path: Option<String>) -> Result<Value> {
    let mut args = vec![
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--no-color",
        "--relative",
    ];
    if path.is_none() {
        args.extend(["--numstat", "-z"]);
    }
    if git(cwd, &["rev-parse", "--verify", "HEAD"]).is_ok() {
        args.push("HEAD");
    } else {
        args.push("--cached");
    }
    args.push("--");
    if let Some(path) = path.as_deref() {
        ensure!(
            !path.is_empty()
                && Path::new(path)
                    .components()
                    .all(|c| matches!(c, Component::Normal(_))),
            "Invalid change path"
        );
        args.push(path);
        let patch = git(cwd, &args)?;
        if !patch.is_empty() {
            return Ok(json!(patch));
        }
        ensure!(
            git(
                cwd,
                &[
                    "ls-files",
                    "--others",
                    "--exclude-standard",
                    "-z",
                    "--",
                    path
                ]
            )? == format!("{path}\0"),
            "Change no longer present"
        );
        let file = crate::editor::access(
            cwd,
            crate::editor::FileRequest {
                session_id: String::new(),
                path: path.into(),
                text: None,
                revision: None,
            },
            false,
        )?;
        let text = file["text"].as_str().unwrap_or_default();
        ensure!(text.len() <= 256 * 1024, "New file too large to preview");
        return Ok(json!(
            text.lines()
                .map(|line| format!("+{line}\n"))
                .collect::<String>()
        ));
    }
    args.push(".");
    let mut files = Vec::new();
    for row in git(cwd, &args)?.split_terminator('\0') {
        let mut fields = row.splitn(3, '\t');
        let added = fields.next().and_then(|n| n.parse::<u64>().ok());
        let removed = fields.next().and_then(|n| n.parse::<u64>().ok());
        if let Some(path) = fields.next() {
            files.push(json!({"path":path,"added":added,"removed":removed}));
        }
    }
    for path in git(
        cwd,
        &[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
        ],
    )?
    .split_terminator('\0')
    {
        files.push(json!({"path":path,"newFile":true,"added":null,"removed":null}));
    }
    let total = files.len();
    files.truncate(500);
    Ok(json!({"files":files,"total":total}))
}
