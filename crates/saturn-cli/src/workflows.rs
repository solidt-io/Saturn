//! Public workflow requests. A dropped reply is never retried automatically.
//! Reuse --request-id to recover a prior launch from the owning daemon.
use crate::client::SaturnClient;
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::io::Write;

const USAGE: &str = "usage: saturn workflow list|reload
       saturn workflow runs --session <id>
       saturn workflow preview-upgrade <package> --approve <hash> [--editable]
       saturn workflow get|cancel|resume <run-id>
       saturn workflow preview|run <workflow-id> --session <id> --prompt <text>
           [--request-id <id>] [--revision <n>] [--preview-id <hash>] [--worktree]
           [--test-run <id> [--failure-index <n>]]";

fn request(args: &[String]) -> Result<(&'static str, Value)> {
    match args {
        [op] if op == "list" => Ok(("workflows.list", json!({}))),
        [op] if op == "reload" => Ok(("workflows.reload", json!({}))),
        [op, id, flag, approval, extra @ ..]
            if op == "preview-upgrade"
                && flag == "--approve"
                && (extra.is_empty() || extra == ["--editable"]) =>
        {
            Ok((
                "workflows.previewUpgrade",
                json!({"op":"upgrade","id":id,
                "approval":approval,"editable":!extra.is_empty()}),
            ))
        }
        [op, id] if matches!(op.as_str(), "get" | "cancel" | "resume") => {
            ensure!(!id.is_empty() && !id.starts_with('-'), USAGE);
            let method = match op.as_str() {
                "get" => "workflows.get",
                "cancel" => "workflows.cancel",
                _ => "workflows.resume",
            };
            Ok((method, json!({"runId":id})))
        }
        [op, flag, sid] if op == "runs" && flag == "--session" && !sid.is_empty() => {
            Ok(("workflows.runs", json!({"sessionId":sid})))
        }
        [op, id, rest @ ..] if matches!(op.as_str(), "preview" | "run") => {
            let mut params = json!({"id":id});
            let mut args = rest.iter();
            while let Some(key) = args.next() {
                let name = match key.as_str() {
                    "--session" => "sessionId",
                    "--prompt" => "prompt",
                    "--request-id" => "requestId",
                    "--revision" => "revision",
                    "--preview-id" => "previewId",
                    "--test-run" => "testRunId",
                    "--failure-index" => "failureIndex",
                    "--worktree" => "worktree",
                    _ => bail!(USAGE),
                };
                ensure!(params.get(name).is_none(), USAGE);
                params[name] = if name == "worktree" {
                    json!(true)
                } else {
                    let raw = args.next().ok_or_else(|| anyhow::anyhow!(USAGE))?;
                    ensure!(!raw.trim().is_empty(), USAGE);
                    if matches!(name, "revision" | "failureIndex") {
                        json!(raw.parse::<u64>()?)
                    } else {
                        json!(raw)
                    }
                };
            }
            ensure!(
                params["sessionId"].is_string() && params["prompt"].is_string(),
                USAGE
            );
            Ok((
                if op == "run" {
                    "workflows.run"
                } else {
                    "workflows.preview"
                },
                params,
            ))
        }
        _ => bail!(USAGE),
    }
}

pub(crate) async fn command(
    args: &[String],
    client: &SaturnClient,
    out: &mut (dyn Write + Send),
) -> Result<i32> {
    let (method, params) = request(args)?;
    let result = client.call(method, params).await?;
    writeln!(out, "{}", serde_json::to_string_pretty(&result)?)?;
    Ok(i32::from(
        method == "workflows.reload" && result["error"].is_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<(&'static str, Value)> {
        request(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn an_explicit_session_and_a_single_requested_action_are_required() {
        for args in [
            &["run", "f", "--prompt", "p"][..],
            &[
                "run",
                "f",
                "--session",
                "s",
                "--prompt",
                "p",
                "--session",
                "x",
            ],
            &["run", "f", "--session", "s", "--prompt", "p", "--revision"],
            &[
                "run",
                "f",
                "--session",
                "s",
                "--prompt",
                "p",
                "--shell",
                "hidden",
            ],
            &["reload", "path.rn"],
        ] {
            assert!(parse(args).is_err());
        }
        let (method, params) = parse(&[
            "run",
            "f",
            "--session",
            "s",
            "--prompt",
            "p",
            "--worktree",
            "--revision",
            "12",
            "--request-id",
            "id",
        ])
        .unwrap();
        assert_eq!(method, "workflows.run");
        assert_eq!(
            params,
            json!({"id":"f","sessionId":"s","prompt":"p","revision":12,
            "requestId":"id","worktree":true})
        );
    }
}
