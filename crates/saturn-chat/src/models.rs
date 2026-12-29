//! The models an agent's own CLI offers, so a new model shows up without a new Saturn.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::Stdio;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use saturn_base::agents::agent_binary;
use saturn_base::config::default_agents;
use saturn_base::protocol::{AgentDef, ChatDriver, Effort};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::detect::codex_home;
use crate::pi::pi_models;

const KEEP: Duration = Duration::from_secs(600);
const FAMILIES: [&str; 4] = ["opus", "sonnet", "fable", "haiku"];

/// Fills in what the installed CLIs report. A list written in config.toml is the user's own and stays as it is.
pub async fn fill_models(agents: &mut [AgentDef]) {
    let defaults = default_agents();
    let found = futures_util::future::join_all(agents.iter_mut().map(|a| {
        let own = defaults.iter().find(|d| d.name == a.name);
        let untouched = own.is_some_and(|d| d.models == a.models && d.run == a.run);
        async move {
            let bin = agent_binary(&a.run).filter(|_| a.installed == Some(true))?;
            match a.chat? {
                ChatDriver::Pi if a.models.is_empty() => Some(pi_models(&bin).await),
                ChatDriver::Claude if untouched => {
                    Some(merge_claude(&a.models, &claude_models(&bin).await))
                }
                ChatDriver::Codex => {
                    let home = a
                        .home
                        .as_ref()
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(codex_home);
                    let (list, efforts) = codex_models(&home.join("models_cache.json"));
                    a.efforts = efforts;
                    (untouched && !list.is_empty()).then_some(list)
                }
                _ => None,
            }
        }
    }))
    .await;
    for (a, list) in agents.iter_mut().zip(found) {
        if let Some(list) = list {
            a.models = list;
        }
        // Portable clients can use the same levels without duplicating
        // fallback tables. Never fill gaps for an external provider.
        for id in &a.models {
            let levels = Effort::fallback(a.chat, id);
            if !levels.is_empty() && !a.efforts.contains_key(id) {
                a.efforts.insert(id.clone(), levels.to_vec());
            }
        }
    }
}

/// Codex keeps the list its server gave it, best first.
fn codex_models(cache: &Path) -> (Vec<String>, BTreeMap<String, Vec<Effort>>) {
    let mut efforts = BTreeMap::new();
    let raw = std::fs::read(cache).unwrap_or_default();
    let v: Value = serde_json::from_slice(&raw).unwrap_or_default();
    let mut list: Vec<(i64, String)> = v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let slug = m["slug"].as_str()?.to_string();
            if let Some(levels) = m["supported_reasoning_levels"].as_array() {
                efforts.insert(
                    slug.clone(),
                    levels
                        .iter()
                        .filter_map(|v| Effort::parse(v["effort"].as_str()?))
                        .filter(|e| *e != Effort::Default)
                        .collect(),
                );
            }
            if m["visibility"] != "list" {
                return None;
            }
            Some((m["priority"].as_i64().unwrap_or(i64::MAX), slug))
        })
        .collect();
    list.sort_by_key(|m| m.0);
    (list.into_iter().map(|m| m.1).collect(), efforts)
}

/// The current models in Claude Code's own picker; the older ones it folds away are left out.
fn parse_claude_models(answer: &Value) -> Vec<String> {
    answer["response"]["response"]["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["overflow"] != true)
        .filter_map(|m| m["resolvedModel"].as_str())
        .filter(|id| id.starts_with("claude-"))
        .map(String::from)
        .collect()
}

fn rank(id: &str) -> (usize, Vec<i64>) {
    let mut parts = id.trim_start_matches("claude-").split('-');
    let family = parts.next().unwrap_or_default();
    let newest_first = parts
        .map(|p| -p.split('[').next().unwrap_or(p).parse::<i64>().unwrap_or(0))
        .collect();
    let at = FAMILIES.iter().position(|f| *f == family);
    (at.unwrap_or(FAMILIES.len()), newest_first)
}

fn merge_claude(known: &[String], reported: &[String]) -> Vec<String> {
    let mut all: Vec<String> = known.to_vec();
    for id in reported {
        if !all.contains(id) {
            all.push(id.clone());
        }
    }
    all.sort_by_cached_key(|id| rank(id));
    all
}

async fn claude_models(bin: &str) -> Vec<String> {
    type Cache = Mutex<HashMap<String, (Instant, Vec<String>)>>;
    static CACHE: LazyLock<Cache> = LazyLock::new(Default::default);
    if let Some((at, list)) = CACHE.lock().ok().and_then(|c| c.get(bin).cloned())
        && at.elapsed() < KEEP
    {
        return list;
    }
    let asked = tokio::time::timeout(Duration::from_secs(10), ask_claude(bin)).await;
    let list = asked.ok().flatten().unwrap_or_default();
    if let Ok(mut c) = CACHE.lock() {
        c.insert(bin.to_string(), (Instant::now(), list.clone()));
    }
    list
}

/// Asks without starting a turn, so it costs no tokens and leaves no conversation behind.
async fn ask_claude(bin: &str) -> Option<Vec<String>> {
    let mut child = tokio::process::Command::new(bin)
        .args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
            "--strict-mcp-config",
            "--settings",
            r#"{"disableAllHooks":true}"#,
        ])
        .current_dir(std::env::temp_dir())
        .env_clear()
        .envs(saturn_base::env::inherited_env())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let ask =
        r#"{"type":"control_request","request_id":"models","request":{"subtype":"initialize"}}"#;
    stdin.write_all(format!("{ask}\n").as_bytes()).await.ok()?;
    let mut lines = BufReader::new(child.stdout.take()?).lines();
    while let Some(line) = lines.next_line().await.ok()? {
        let v: Value = serde_json::from_str(&line).unwrap_or_default();
        if v["type"] == "control_response" {
            return Some(parse_claude_models(&v));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn adds_what_claude_reports_newest_first() {
        let answer = json!({ "type": "control_response", "response": { "response": { "models": [
            { "value": "default", "resolvedModel": "claude-opus-5-5" },
            { "value": "opus", "resolvedModel": "claude-opus-5-5" },
            { "value": "sonnet", "resolvedModel": "claude-sonnet-6" },
            { "value": "claude-opus-4-8", "resolvedModel": "claude-opus-4-8", "overflow": true },
        ] } } });
        let got = parse_claude_models(&answer);
        assert_eq!(
            merge_claude(
                &ids(&["claude-opus-5-6", "claude-sonnet-5-5", "claude-haiku-5-5"]),
                &got
            ),
            [
                "claude-opus-5-6",
                "claude-opus-5-5",
                "claude-sonnet-6",
                "claude-sonnet-5-5",
                "claude-haiku-5-5"
            ]
        );
    }

    #[test]
    fn reads_the_models_codex_lists() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("models_cache.json");
        assert!(codex_models(&file).0.is_empty());
        let cache = json!({ "models": [
            { "slug": "b", "priority": 2, "visibility": "list" },
            { "slug": "hidden", "priority": 0, "visibility": "hide" },
            { "slug": "a", "priority": 1, "visibility": "list", "supported_reasoning_levels":[{"effort":"high"},{"effort":"persistent"},{"effort":"unknown"}] },
        ] });
        std::fs::write(&file, cache.to_string()).unwrap();
        let (models, levels) = codex_models(&file);
        assert_eq!(models, ["a", "b"]);
        assert_eq!(levels["a"], [Effort::High, Effort::Persistent]);
        assert!(Effort::Persistent.validate(Some(ChatDriver::Pi)).is_err());
    }

    #[tokio::test]
    async fn leaves_a_list_from_the_config_alone() {
        let mut agents = default_agents();
        agents.retain(|a| a.name == "claude");
        agents[0].models = ids(&["claude-opus-5-5"]);
        agents[0].installed = Some(true);
        fill_models(&mut agents).await;
        assert_eq!(agents[0].models, ["claude-opus-5-5"]);
    }
}
