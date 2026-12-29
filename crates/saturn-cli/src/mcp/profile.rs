//! Owner commands never share the WebSocket used by a stdio adapter.
use super::SaturnClient;
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::io::Write;

const USAGE: &str = "usage: saturn mcp profile inspect --parent <session>
       saturn mcp profile set session|role|project <profile> --parent <session> [--revision <n>]
       saturn mcp profile reset session|role|project --parent <session> [--revision <n>]
       saturn mcp profile role <role> --parent <session> [--revision <n>]
       saturn mcp profile reset-role --parent <session> [--revision <n>]
       saturn mcp profile decide <approval-id> allow|deny --parent <session>";

fn request(args: &[String], parent: &str) -> Result<(&'static str, Value)> {
    ensure!(!parent.trim().is_empty(), USAGE);
    let (args, revision) = match args {
        [rest @ .., flag, n] if flag == "--revision" => (rest, Some(n.parse::<u64>()?)),
        _ => (args, None),
    };
    let mut params = json!({"sessionId":parent});
    let method = match args {
        [op] if op == "inspect" && revision.is_none() => "mcp.inspect",
        [op, group, pick @ ..]
            if matches!(group.as_str(), "session" | "role" | "project")
                && (op == "reset" && pick.is_empty() || op == "set" && pick.len() == 1) =>
        {
            params["scope"] = json!(group);
            params["profile"] = json!(pick.first());
            "mcp.configure"
        }
        [op, name @ ..]
            if (op == "role" && name.len() == 1) || (op == "reset-role" && name.is_empty()) =>
        {
            params["role"] = json!(name.first());
            "mcp.role"
        }
        [op, id, decision]
            if op == "decide"
                && matches!(decision.as_str(), "allow" | "deny")
                && revision.is_none() =>
        {
            params["id"] = json!(id);
            params["allow"] = json!(decision == "allow");
            "mcp.decide"
        }
        _ => bail!(USAGE),
    };
    if let Some(revision) = revision {
        params["revision"] = json!(revision);
    }
    Ok((method, params))
}

pub(crate) async fn command(
    args: &[String],
    parent: &str,
    client: &SaturnClient,
    out: &mut (dyn Write + Send),
) -> Result<i32> {
    let (method, params) = request(args, parent)?;
    let result = client.call(method, params).await?;
    writeln!(out, "{}", serde_json::to_string_pretty(&result)?)?;
    Ok(0)
}

#[test]
fn no_implicit_confirmation() {
    let args = |words: &str| {
        words
            .split_ascii_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        request(&args("set role empty --revision 2"), "s").unwrap(),
        (
            "mcp.configure",
            json!({"sessionId":"s","scope":"role","profile":"empty","revision":2})
        )
    );
    assert_eq!(
        request(&args("reset session"), "s").unwrap().1["profile"],
        Value::Null
    );
    assert!(request(&args("decide 1"), "s").is_err());
    assert!(request(&args("decide 1 yes"), "s").is_err());
    assert!(request(&args("set project"), "s").is_err());
}
