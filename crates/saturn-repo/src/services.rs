//! Port of packages/daemon/src/services.ts: docker compose per checkout, with project names and host ports
//! moved per worktree slot so several checkouts of one repo can run their stacks side by side.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use saturn_base::paths::{normalize, resolve};
use saturn_base::protocol::{RepoConfig, ServiceAction, ServiceInfo, ServiceState};
use serde_json::{Map, Value};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::js;
use crate::logs::{Level, group_logs};
use crate::repo_config::override_file;

pub const PORT_STEP: u32 = 100;
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_BUFFER: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct ComposeTarget {
    pub cwd: String,
    pub files: Vec<String>,
    pub project: String,
    pub env: BTreeMap<String, String>,
}

fn re(p: &str) -> Regex {
    Regex::new(p).expect("static regex")
}

static NON_ALNUM: LazyLock<Regex> = LazyLock::new(|| re(r"[^a-z0-9]+"));
static EDGE_DASHES: LazyLock<Regex> = LazyLock::new(|| re(r"^-+|-+$"));
static TRAILING_DASHES: LazyLock<Regex> = LazyLock::new(|| re(r"-+$"));
static ERRORISH: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)error|cannot|denied|not found|invalid"));
static BYTES: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^\s*([\d.]+)\s*([a-z]+)"));
static PREFIXED: LazyLock<Regex> = LazyLock::new(|| re(r"^(\S+?)(?:-\d+)?\s+\| ([^\r\n]*)$"));
static DIGITS: LazyLock<Regex> = LazyLock::new(|| re(r"\d+"));

/// Compose only merges the .override file on its own when no -f is given, and Saturn always passes -f.
pub fn compose_files(cwd: &str, cfg: &RepoConfig) -> Vec<String> {
    let Some(compose) = &cfg.services.compose else {
        return Vec::new();
    };
    let file = if compose.starts_with('/') {
        compose.clone()
    } else {
        resolve(&Path::new(cwd).join(compose).to_string_lossy())
    };
    let over = override_file(&file);
    if over != file && Path::new(&over).exists() {
        vec![file, over]
    } else {
        vec![file]
    }
}

fn part(s: &str) -> String {
    EDGE_DASHES
        .replace_all(&NON_ALNUM.replace_all(&s.to_lowercase(), "-"), "")
        .into_owned()
}

pub fn compose_project(project: &str, branch: Option<&str>, slot: u32) -> String {
    let b = part(branch.unwrap_or(""));
    let b = if !b.is_empty() {
        b
    } else if slot != 0 {
        format!("slot{slot}")
    } else {
        "main".into()
    };
    let p = part(project);
    let name = ["saturn", if p.is_empty() { "project" } else { &p }, &b].join("-");
    let cut: String = name.chars().take(63).collect();
    TRAILING_DASHES.replace(&cut, "").into_owned()
}

pub fn port_env(ports: &BTreeMap<String, u16>, slot: u32) -> BTreeMap<String, String> {
    let mut env = BTreeMap::from([("SATURN_SLOT".to_string(), slot.to_string())]);
    for (name, base) in ports {
        env.insert(
            name.clone(),
            (u64::from(*base) + u64::from(slot) * u64::from(PORT_STEP)).to_string(),
        );
    }
    env
}

pub fn action_args(action: ServiceAction, service: Option<&str>) -> Vec<String> {
    let service = service.filter(|s| !s.is_empty());
    let svc: Vec<String> = service.map(|s| vec![s.to_string()]).unwrap_or_default();
    let head: &[&str] = match action {
        ServiceAction::Up => &["up", "-d"],
        ServiceAction::Build => &["up", "-d", "--build"],
        ServiceAction::Down => match service {
            Some(s) => return vec!["rm".into(), "-s".into(), "-f".into(), s.into()],
            None => return vec!["down".into()],
        },
        other => {
            return std::iter::once(other.as_str().to_string())
                .chain(svc)
                .collect();
        }
    };
    head.iter().map(|s| s.to_string()).chain(svc).collect()
}

pub fn compose_args<S: AsRef<str>>(t: &ComposeTarget, args: &[S]) -> Vec<String> {
    let mut out = vec!["compose".to_string(), "-p".into(), t.project.clone()];
    for f in &t.files {
        out.push("-f".into());
        out.push(f.clone());
    }
    out.extend(args.iter().map(|a| a.as_ref().to_string()));
    out
}

async fn read_all(r: Option<impl tokio::io::AsyncRead + Unpin>) -> Vec<u8> {
    let mut buf = Vec::new();
    if let Some(r) = r {
        let _ = r.take(MAX_BUFFER as u64).read_to_end(&mut buf).await;
    }
    buf
}

/// Picks the line of stderr that says what went wrong, the way the TS version reads execFile's error.
pub fn compose_error(stderr: &str, fallback: &str) -> String {
    let lines: Vec<&str> = stderr
        .trim()
        .split('\n')
        .filter(|l| !l.is_empty())
        .collect();
    let line = lines
        .iter()
        .find(|l| ERRORISH.is_match(l))
        .or(lines.last())
        .copied()
        .unwrap_or(fallback);
    js::head(line.trim(), 400)
}

/// Runs `docker compose` for the target and returns stdout; the error is one useful line of stderr.
pub async fn compose<S: AsRef<str>>(
    t: &ComposeTarget,
    args: &[S],
    timeout: Duration,
) -> anyhow::Result<String> {
    let argv = compose_args(t, args);
    let mut child = match Command::new("docker")
        .args(&argv)
        .current_dir(&t.cwd)
        .envs(&t.env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            anyhow::bail!("docker is not installed or not on PATH")
        }
        Err(e) => anyhow::bail!(compose_error("", &e.to_string())),
    };
    let (so, se) = (child.stdout.take(), child.stderr.take());
    let out = tokio::spawn(read_all(so));
    let err = tokio::spawn(read_all(se));
    let status = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(s) => s.ok(),
        Err(_) => {
            let _ = child.kill().await;
            None
        }
    };
    let stdout = String::from_utf8_lossy(&out.await.unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&err.await.unwrap_or_default()).into_owned();
    if status.is_some_and(|s| s.success()) {
        return Ok(stdout);
    }
    let fallback = format!("Command failed: docker {}", argv.join(" "));
    anyhow::bail!(compose_error(&stderr, &fallback))
}

fn rows(out: &str) -> Vec<Value> {
    let text = out.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let keep = |v: &Value| v.is_object() || v.is_array();
    if text.starts_with('[') {
        return match serde_json::from_str::<Value>(text) {
            Ok(Value::Array(a)) => a.into_iter().filter(keep).collect(),
            _ => Vec::new(),
        };
    }
    text.split('\n')
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(keep)
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct PsRow {
    pub container: String,
    pub info: ServiceInfo,
}

fn state_of(s: &str) -> ServiceState {
    match s {
        "running" => ServiceState::Running,
        "restarting" => ServiceState::Restarting,
        "paused" => ServiceState::Paused,
        "created" => ServiceState::Created,
        "dead" => ServiceState::Dead,
        _ => ServiceState::Exited,
    }
}

fn get<'a>(r: &'a Value, k: &str) -> Option<&'a Value> {
    r.get(k).filter(|v| !v.is_null())
}

pub fn parse_ps(out: &str) -> Vec<PsRow> {
    rows(out)
        .iter()
        .filter_map(|r| {
            let Some(Value::String(service)) = r.get("Service") else {
                return None;
            };
            let state = js::string_or_empty(get(r, "State")).to_lowercase();
            let mut ports: Vec<String> = Vec::new();
            for p in r
                .get("Publishers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(n) = p.get("PublishedPort").and_then(Value::as_f64)
                    && n > 0.0
                {
                    let port = format!(":{}", js::number(n));
                    if !ports.contains(&port) {
                        ports.push(port);
                    }
                }
            }
            Some(PsRow {
                container: js::string_or_empty(get(r, "Name").or_else(|| get(r, "Names"))),
                info: ServiceInfo {
                    name: service.clone(),
                    state: state_of(&state),
                    status: js::string_or_empty(get(r, "Status")),
                    health: r
                        .get("Health")
                        .and_then(Value::as_str)
                        .filter(|h| !h.is_empty())
                        .map(Into::into),
                    image: r.get("Image").and_then(Value::as_str).map(Into::into),
                    ports,
                    cpu: None,
                    mem: None,
                    errors: 0,
                },
            })
        })
        .collect()
}

fn unit(u: &str) -> Option<f64> {
    Some(match u {
        "b" => 1.0,
        "kb" => 1e3,
        "mb" => 1e6,
        "gb" => 1e9,
        "kib" => 1024.0,
        "mib" => 1024f64.powi(2),
        "gib" => 1024f64.powi(3),
        "tib" => 1024f64.powi(4),
        _ => return None,
    })
}

pub fn bytes(text: &str) -> Option<f64> {
    let m = BYTES.captures(text)?;
    let unit = unit(&m[2].to_lowercase())?;
    let n: f64 = m[1].parse().ok()?;
    Some((n * unit).round())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stat {
    pub cpu: Option<f64>,
    pub mem: Option<f64>,
}

pub fn parse_stats(out: &str) -> HashMap<String, Stat> {
    let mut map = HashMap::new();
    for r in rows(out) {
        let cpu =
            js::parse_float(&js::string_or_empty(get(&r, "CPUPerc"))).filter(|c| c.is_finite());
        let mem = bytes(&js::string_or_empty(get(&r, "MemUsage")));
        map.insert(js::string_or_empty(get(&r, "Name")), Stat { cpu, mem });
    }
    map
}

pub fn error_counts(out: &str) -> HashMap<String, u32> {
    let mut order: Vec<String> = Vec::new();
    let mut by_service: HashMap<String, Vec<String>> = HashMap::new();
    for line in out.split('\n') {
        let Some(m) = PREFIXED.captures(line) else {
            continue;
        };
        let svc = m[1].to_string();
        if !by_service.contains_key(&svc) {
            order.push(svc.clone());
        }
        by_service.entry(svc).or_default().push(m[2].to_string());
    }
    order
        .into_iter()
        .map(|svc| {
            let n = by_service
                .get(&svc)
                .map(|lines| {
                    group_logs(lines, 0)
                        .iter()
                        .filter(|e| e.level == Some(Level::Error))
                        .count()
                })
                .unwrap_or(0);
            (svc, n as u32)
        })
        .collect()
}

pub fn merge_services(
    names: &[String],
    ps: &[PsRow],
    stats: &HashMap<String, Stat>,
    errors: &HashMap<String, u32>,
) -> Vec<ServiceInfo> {
    let mut all: Vec<&str> = names.iter().map(String::as_str).collect();
    all.extend(
        ps.iter()
            .map(|p| p.info.name.as_str())
            .filter(|n| !names.iter().any(|x| x == n)),
    );
    all.into_iter()
        .map(|name| {
            let row = ps
                .iter()
                .find(|p| p.info.name == name && p.info.state == ServiceState::Running)
                .or_else(|| ps.iter().find(|p| p.info.name == name));
            let base = row.map(|r| r.info.clone()).unwrap_or_else(|| ServiceInfo {
                name: name.into(),
                state: ServiceState::Missing,
                status: "not created".into(),
                health: None,
                image: None,
                ports: Vec::new(),
                cpu: None,
                mem: None,
                errors: 0,
            });
            let st = row.and_then(|r| stats.get(&r.container));
            ServiceInfo {
                cpu: st.and_then(|s| s.cpu),
                mem: st.and_then(|s| s.mem),
                errors: errors.get(name).copied().unwrap_or(0),
                ..base
            }
        })
        .collect()
}

fn shift_port(v: &str, by: u32) -> String {
    DIGITS
        .replace_all(v, |c: &regex::Captures<'_>| match c[0].parse::<f64>() {
            Ok(n) => js::number(n + f64::from(by)),
            Err(_) => c[0].to_string(),
        })
        .into_owned()
}

fn published(p: &Value) -> Option<&Value> {
    p.get("published").filter(|v| v.as_str() != Some(""))
}

/// Rendered with the main checkout's env, so ports written as 80:80 and as ${API_PORT:-3000} both end up moved by the same step and fixed container names stop clashing.
pub fn slot_override(config: &str, slot: u32) -> Option<String> {
    let doc: Value = serde_json::from_str(config).ok()?;
    let empty = Map::new();
    let services = doc
        .get("services")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let mut out: Vec<String> = Vec::new();
    for (name, svc) in services {
        let mut lines: Vec<String> = Vec::new();
        if svc.get("container_name").is_some_and(Value::is_string) {
            lines.push("    container_name: !reset null".into());
        }
        let ports: &[Value] = svc
            .get("ports")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if ports.iter().any(|p| published(p).is_some()) {
            lines.push("    ports: !override".into());
            for p in ports {
                let moved = match (published(p), p.as_object()) {
                    (Some(v), Some(o)) => {
                        let mut o = o.clone();
                        o.insert(
                            "published".into(),
                            Value::String(shift_port(&js::string(v), slot * PORT_STEP)),
                        );
                        Value::Object(o)
                    }
                    _ => p.clone(),
                };
                lines.push(format!("      - {}", js::stringify(&moved)));
            }
        }
        if !lines.is_empty() {
            out.push(format!("  {}:", js::quote(name)));
            out.extend(lines);
        }
    }
    if out.is_empty() {
        return None;
    }
    let mut all = vec!["services:".to_string()];
    all.extend(out);
    all.push(String::new());
    Some(all.join("\n"))
}

/// From core.ts: maps a path from a stack trace or test report (often a container path like /app/src/x.ts)
/// onto the checkout, by trying ever shorter tails of it below `cwd`.
pub fn locate(file: &str, cwd: &str) -> String {
    let absolute = file.starts_with('/');
    let abs = if absolute {
        file.to_string()
    } else {
        resolve(&Path::new(cwd).join(file).to_string_lossy())
    };
    if Path::new(&abs).exists() || !Path::new(cwd).exists() {
        return abs;
    }
    let parts: Vec<&str> = file.split('/').filter(|p| !p.is_empty()).collect();
    for i in (if absolute { 0 } else { 1 })..parts.len() {
        let candidate = normalize(
            &parts[i..]
                .iter()
                .fold(Path::new(cwd).to_path_buf(), |p, s| p.join(s)),
        );
        if Path::new(&candidate).exists() {
            return candidate;
        }
    }
    abs
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn ps() -> Value {
        json!([
            {
                "ID": "08f3e19fceae",
                "Image": "oven/bun:1.4-alpine",
                "Name": "saturn-demo-main-api-1",
                "Service": "api",
                "State": "running",
                "Status": "Up 3 seconds",
                "Health": "",
                "Publishers": [
                    { "URL": "0.0.0.0", "TargetPort": 3000, "PublishedPort": 13000, "Protocol": "tcp" },
                    { "URL": "::", "TargetPort": 3000, "PublishedPort": 13000, "Protocol": "tcp" },
                ],
            },
            { "ID": "21ef", "Image": "postgres:18-alpine", "Name": "saturn-demo-main-db-1", "Service": "db", "State": "exited", "Status": "Exited (0) 2 minutes ago", "Health": "", "Publishers": [{ "URL": "", "TargetPort": 5432, "PublishedPort": 0, "Protocol": "tcp" }] },
        ])
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn names_compose_projects_per_project_and_branch() {
        assert_eq!(
            compose_project("Demo API", Some("feat/rate-limit"), 1),
            "saturn-demo-api-feat-rate-limit"
        );
        assert_eq!(compose_project("demo", None, 0), "saturn-demo-main");
        assert_eq!(compose_project("demo", None, 3), "saturn-demo-slot3");
        assert!(compose_project(&"x".repeat(80), Some("b"), 0).len() <= 63);
        assert_eq!(compose_project("--", Some("//"), 0), "saturn-project-main");
    }

    #[test]
    fn shifts_ports_by_slot() {
        let p = |v: &[(&str, u16)]| {
            v.iter()
                .map(|(k, n)| (k.to_string(), *n))
                .collect::<BTreeMap<_, _>>()
        };
        let e = |v: &[(&str, &str)]| {
            v.iter()
                .map(|(k, n)| (k.to_string(), n.to_string()))
                .collect::<BTreeMap<_, _>>()
        };
        assert_eq!(
            port_env(&p(&[("API_PORT", 3000), ("DB_PORT", 5432)]), 0),
            e(&[
                ("SATURN_SLOT", "0"),
                ("API_PORT", "3000"),
                ("DB_PORT", "5432")
            ])
        );
        assert_eq!(
            port_env(&p(&[("API_PORT", 3000)]), 2),
            e(&[("SATURN_SLOT", "2"), ("API_PORT", "3200")])
        );
    }

    #[test]
    fn maps_actions_to_compose_arguments() {
        assert_eq!(action_args(ServiceAction::Up, None), s(&["up", "-d"]));
        assert_eq!(
            action_args(ServiceAction::Build, Some("api")),
            s(&["up", "-d", "--build", "api"])
        );
        assert_eq!(action_args(ServiceAction::Down, None), s(&["down"]));
        assert_eq!(
            action_args(ServiceAction::Down, Some("db")),
            s(&["rm", "-s", "-f", "db"])
        );
        assert_eq!(
            action_args(ServiceAction::Restart, Some("api")),
            s(&["restart", "api"])
        );
        assert_eq!(action_args(ServiceAction::Stop, Some("")), s(&["stop"]));
    }

    #[test]
    fn builds_compose_argv_and_picks_the_error_line() {
        let t = ComposeTarget {
            cwd: "/r".into(),
            files: s(&["/r/a.yml", "/r/b.yml"]),
            project: "saturn-x-main".into(),
            env: BTreeMap::new(),
        };
        assert_eq!(
            compose_args(&t, &["ps", "-a"]),
            s(&[
                "compose",
                "-p",
                "saturn-x-main",
                "-f",
                "/r/a.yml",
                "-f",
                "/r/b.yml",
                "ps",
                "-a"
            ])
        );
        assert_eq!(
            compose_error(
                "WARN x\nError response from daemon: no such service\nbye\n",
                "f"
            ),
            "Error response from daemon: no such service"
        );
        assert_eq!(compose_error("one\n  two  \n", "f"), "two");
        assert_eq!(
            compose_error("", "Command failed: docker compose"),
            "Command failed: docker compose"
        );
    }

    #[test]
    fn parses_compose_ps_as_lines_or_as_an_array() {
        let all = ps();
        let lines_text = all
            .as_array()
            .expect("array")
            .iter()
            .map(|r| r.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let lines = parse_ps(&lines_text);
        assert_eq!(lines, parse_ps(&all.to_string()));
        let got: Vec<(String, ServiceState, Vec<String>)> = lines
            .iter()
            .map(|r| (r.container.clone(), r.info.state, r.info.ports.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "saturn-demo-main-api-1".into(),
                    ServiceState::Running,
                    s(&[":13000"])
                ),
                ("saturn-demo-main-db-1".into(), ServiceState::Exited, vec![])
            ]
        );
        assert_eq!(lines[0].info.health, None);
        assert_eq!(lines[0].info.image.as_deref(), Some("oven/bun:1.4-alpine"));
        assert!(parse_ps("not json\n").is_empty());
    }

    #[test]
    fn parses_docker_stats() {
        assert_eq!(
            bytes("15.72MiB / 125.2GiB"),
            Some((15.72 * 1024f64.powi(2)).round())
        );
        assert_eq!(bytes("512kB"), Some(512_000.0));
        assert_eq!(bytes("--"), None);
        let st = parse_stats(
            r#"{"CPUPerc":"4.20%","MemUsage":"182MiB / 15GiB","Name":"saturn-demo-main-api-1"}"#,
        );
        assert_eq!(
            st.get("saturn-demo-main-api-1"),
            Some(&Stat {
                cpu: Some(4.2),
                mem: Some(182.0 * 1024f64.powi(2))
            })
        );
    }

    #[test]
    fn counts_errors_per_service_from_prefixed_logs() {
        let out = [
            r#"api-1  | 2026-11-25T06:37:20Z {"level":50,"msg":"boom"}"#,
            "api-1  | 2026-11-25T06:37:21Z TypeError: x",
            "api-1  | 2026-11-25T06:37:21Z     at f (/app/a.js:1:1)",
            r#"my-worker-2  | 2026-11-25T06:37:22Z {"level":"error","msg":"again"}"#,
            "db-1  | 2026-11-25T06:37:22Z LOG:  database system is ready",
        ]
        .join("\n");
        assert_eq!(
            error_counts(&out),
            HashMap::from([("api".into(), 2), ("my-worker".into(), 1), ("db".into(), 0)])
        );
    }

    #[test]
    fn lists_services_that_are_defined_but_not_created() {
        let merged = merge_services(
            &s(&["api", "db", "mail"]),
            &parse_ps(&ps().to_string()),
            &parse_stats(
                r#"{"CPUPerc":"1%","MemUsage":"1MiB / 1GiB","Name":"saturn-demo-main-api-1"}"#,
            ),
            &HashMap::from([("api".into(), 3)]),
        );
        let got: Vec<(&str, ServiceState, Option<f64>, u32)> = merged
            .iter()
            .map(|s| (s.name.as_str(), s.state, s.cpu, s.errors))
            .collect();
        assert_eq!(
            got,
            vec![
                ("api", ServiceState::Running, Some(1.0), 3),
                ("db", ServiceState::Exited, None, 0),
                ("mail", ServiceState::Missing, None, 0)
            ]
        );
        assert_eq!(merged[2].status, "not created");
    }

    #[test]
    fn finds_the_compose_file_and_container_paths_in_the_checkout() {
        let tmp = tempfile::Builder::new()
            .prefix("saturn-svc-")
            .tempdir()
            .expect("tempdir");
        let dir = tmp.path().to_string_lossy().into_owned();
        let join = |p: &str| tmp.path().join(p).to_string_lossy().into_owned();
        let cfg = |compose: Option<&str>| RepoConfig {
            path: dir.clone(),
            has_config: false,
            setup: vec![],
            commands: vec![],
            tests: vec![],
            services: saturn_base::protocol::RepoServices {
                compose: compose.map(Into::into),
                ports: BTreeMap::new(),
            },
            errors: vec![],
        };
        assert!(compose_files(&dir, &cfg(None)).is_empty());
        fs::write(join("docker-compose.yml"), "services: {}\n").expect("write");
        assert_eq!(
            compose_files(&dir, &cfg(Some("docker-compose.yml"))),
            vec![join("docker-compose.yml")]
        );
        fs::write(join("docker-compose.override.yml"), "services: {}\n").expect("write");
        assert_eq!(
            compose_files(&dir, &cfg(Some("docker-compose.yml"))),
            vec![
                join("docker-compose.yml"),
                join("docker-compose.override.yml")
            ]
        );
        assert_eq!(
            compose_files(&dir, &cfg(Some("ops/dev.yaml"))),
            vec![join("ops/dev.yaml")]
        );
        fs::create_dir_all(tmp.path().join("src/routes")).expect("mkdir");
        fs::write(join("src/routes/usage.js"), "").expect("write");
        assert_eq!(
            locate("/app/src/routes/usage.js", &dir),
            join("src/routes/usage.js")
        );
        assert_eq!(
            locate("src/routes/usage.js", &dir),
            join("src/routes/usage.js")
        );
        assert_eq!(locate("/nowhere/else.js", &dir), "/nowhere/else.js");
    }

    #[test]
    fn moves_fixed_host_ports_and_container_names_for_a_worktree() {
        let config = json!({
            "services": {
                "web": { "container_name": "web", "ports": [{ "target": 80, "published": "80" }, { "target": 9000, "published": "9000-9002", "host_ip": "127.0.0.1" }] },
                "worker": { "image": "x", "ports": [{ "target": 5000 }] },
                "cache": { "image": "redis" },
            },
        })
        .to_string();
        assert_eq!(
            slot_override(&config, 2).as_deref(),
            Some(
                [
                    "services:",
                    r#"  "web":"#,
                    "    container_name: !reset null",
                    "    ports: !override",
                    r#"      - {"target":80,"published":"280"}"#,
                    r#"      - {"target":9000,"published":"9200-9202","host_ip":"127.0.0.1"}"#,
                    "",
                ]
                .join("\n")
                .as_str()
            )
        );
        assert_eq!(
            slot_override(
                &json!({ "services": { "cache": { "image": "redis" } } }).to_string(),
                1
            ),
            None
        );
        assert_eq!(slot_override("not json", 1), None);
    }
}
