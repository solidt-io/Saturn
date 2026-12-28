use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use chrono::{Datelike, Local, TimeZone};
use regex::Regex;
use saturn_base::paths::home;
use saturn_base::protocol::{Access, ChatDriver};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    pub comm: String,
    /// Start time in clock ticks since boot, as /proc reports it.
    pub ticks: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub driver: ChatDriver,
    pub ref_: String,
    pub access: Access,
    /// The Codex home the CLI runs with, which tells its login.
    pub home: Option<PathBuf>,
}

const TICK_MS: f64 = 10.0;
const FULL: [&str; 3] = [
    "--dangerously-skip-permissions",
    "--dangerously-bypass-approvals-and-sandbox",
    "--yolo",
];

pub fn access_of(args: &[String]) -> Access {
    if args
        .iter()
        .any(|a| FULL.contains(&a.as_str()) || a == "--permission-mode=bypassPermissions")
    {
        return Access::Full;
    }
    let mut mode: Vec<&str> = Vec::new();
    for (i, a) in args.iter().enumerate() {
        if a == "--permission-mode" {
            if let Some(n) = args.get(i + 1) {
                mode.push(n);
            }
        } else if let Some(v) = a.strip_prefix("--permission-mode=") {
            mode.push(v);
        }
    }
    if mode.contains(&"bypassPermissions") {
        return Access::Full;
    }
    if mode.contains(&"auto") || args.iter().any(|a| a == "--approve-for-me") {
        Access::Auto
    } else {
        Access::Ask
    }
}

fn env_dir(name: &str, fallback: &str) -> PathBuf {
    match std::env::var_os(name) {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => home().join(fallback),
    }
}

pub fn claude_home() -> PathBuf {
    env_dir("CLAUDE_CONFIG_DIR", ".claude")
}

pub fn codex_home() -> PathBuf {
    env_dir("CODEX_HOME", ".codex")
}

/// The comm field is in parentheses and may itself contain spaces and parentheses, so split after the last one.
pub fn parse_stat(pid: i32, stat: &str) -> Option<Proc> {
    let end = stat.rfind(')')?;
    let start = stat.find('(')?;
    let f: Vec<&str> = stat.get(end + 2..)?.split(' ').collect();
    Some(Proc {
        pid,
        ppid: f.get(1)?.parse().ok()?,
        comm: stat.get(start + 1..end)?.to_string(),
        ticks: f.get(19)?.parse().ok()?,
    })
}

/// Follow only session descendants. Unrelated processes on a busy host must not
/// slow terminal detection or resource sampling. Each thread may have children.
pub fn session_procs(roots: impl IntoIterator<Item = i32>) -> HashMap<i32, Proc> {
    let mut pending: VecDeque<_> = roots.into_iter().collect();
    let mut all = HashMap::new();
    let mut budget = 8192usize;
    while let Some(pid) = pending.pop_front() {
        if all.contains_key(&pid) || pid <= 0 {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some(process) = parse_stat(pid, &stat) else {
            continue;
        };
        all.insert(pid, process);
        if budget == 0 {
            continue;
        }
        let Ok(tasks) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
            continue;
        };
        for task in tasks.flatten().take(budget) {
            budget -= 1;
            let Ok(children) = std::fs::read_to_string(task.path().join("children")) else {
                continue;
            };
            let room = 8192usize.saturating_sub(all.len() + pending.len());
            pending.extend(
                children
                    .split_whitespace()
                    .take(room)
                    .filter_map(|s| s.parse::<i32>().ok()),
            );
        }
    }
    all
}

pub fn procs() -> HashMap<i32, Proc> {
    let mut all = HashMap::new();
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return all;
    };
    for e in dir.flatten() {
        let name = e.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|n| n.parse::<i32>().ok())
        else {
            continue;
        };
        if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            && let Some(p) = parse_stat(pid, &stat)
        {
            all.insert(p.pid, p);
        }
    }
    all
}

/// The root and everything below it, newest first, so an agent started later in the same shell wins.
pub fn descendants(all: &HashMap<i32, Proc>, root: i32) -> Vec<Proc> {
    let mut kids: HashMap<i32, Vec<&Proc>> = HashMap::new();
    let mut sorted: Vec<&Proc> = all.values().collect();
    sorted.sort_by_key(|p| p.pid);
    for p in sorted {
        kids.entry(p.ppid).or_default().push(p);
    }
    let mut out: Vec<Proc> = Vec::new();
    let mut queue: VecDeque<&Proc> = all.get(&root).into_iter().collect();
    let mut seen = std::collections::HashSet::new();
    while let Some(p) = queue.pop_front() {
        if !seen.insert(p.pid) {
            continue;
        }
        out.push(p.clone());
        queue.extend(kids.get(&p.pid).into_iter().flatten());
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.ticks));
    out
}

fn argv(pid: i32) -> Vec<String> {
    std::fs::read(format!("/proc/{pid}/cmdline"))
        .map(|b| {
            String::from_utf8_lossy(&b)
                .split('\0')
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

fn env_of(pid: i32, name: &str) -> Option<String> {
    let raw = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    String::from_utf8_lossy(&raw)
        .split('\0')
        .find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='))
        .filter(|v| !v.is_empty())
        .map(String::from)
}

fn boot_ms() -> f64 {
    static BTIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^btime (\d+)$").unwrap());
    let stat = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    BTIME
        .captures(&stat)
        .and_then(|m| m[1].parse::<f64>().ok())
        .map_or(0.0, |s| s * 1000.0)
}

/// Claude Code registers each running CLI in sessions/<pid>.json with the session it is on, which changes on /clear and /resume.
pub fn claude_session_of(p: &Proc, home: &Path) -> Option<String> {
    let f = home.join("sessions").join(format!("{}.json", p.pid));
    let raw = std::fs::read_to_string(f).ok()?;
    let j: Value = serde_json::from_str(&raw).ok()?;
    if let Some(start) = j.get("procStart") {
        let s = match start {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        if s != p.ticks.to_string() {
            return None;
        }
    }
    j.get("sessionId")
        .and_then(|v| v.as_str())
        .map(String::from)
}

fn is_codex(p: &Proc, args: &[String]) -> bool {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\.?codex(-wrapped)?$").unwrap());
    let base = args
        .first()
        .map(|a| a.rsplit('/').next().unwrap_or("").to_string())
        .unwrap_or_default();
    [p.comm.as_str(), base.as_str()]
        .iter()
        .any(|n| NAME.is_match(n))
        && !args.iter().any(|a| a == "app-server")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rollout {
    pub id: String,
    pub cwd: String,
}

/// Reads the first line of a rollout, which can be long because it carries the base instructions.
fn first_line(file: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(file)?;
    let mut out: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 65536];
    while out.len() < 4 << 20 {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        match buf[..n].iter().position(|&b| b == b'\n') {
            Some(nl) => {
                out.extend_from_slice(&buf[..nl]);
                break;
            }
            None => out.extend_from_slice(&buf[..n]),
        }
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

static METAS: LazyLock<Mutex<HashMap<PathBuf, Option<Rollout>>>> = LazyLock::new(Mutex::default);

pub fn rollout_meta(file: &Path) -> Option<Rollout> {
    if let Some(m) = METAS.lock().ok().and_then(|c| c.get(file).cloned()) {
        return m;
    }
    let meta = first_line(file)
        .ok()
        .and_then(|l| serde_json::from_str::<Value>(&l).ok())
        .and_then(|m| {
            if m.get("type")?.as_str()? != "session_meta" {
                return None;
            }
            let p = m.get("payload")?;
            Some(Rollout {
                id: p.get("id")?.as_str()?.into(),
                cwd: p.get("cwd")?.as_str()?.into(),
            })
        });
    if let Ok(mut c) = METAS.lock() {
        c.insert(file.to_path_buf(), meta.clone());
    }
    meta
}

#[derive(Clone, Debug, PartialEq)]
pub struct RolloutFile {
    pub file: PathBuf,
    /// Milliseconds since the epoch.
    pub mtime: f64,
}

fn desc(d: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(d) else {
        return Vec::new();
    };
    let mut names: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .collect();
    names.sort();
    names.reverse();
    names
}

fn mtime_ms(p: &Path) -> Option<f64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(m.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64() * 1000.0)
}

/// Codex files threads under sessions/YYYY/MM/DD; only the last few days are searched, which covers what a running CLI writes to.
pub fn recent_rollouts(home: &Path, days: usize) -> Vec<RolloutFile> {
    let root = home.join("sessions");
    let mut out = Vec::new();
    let mut seen = 0;
    for y in desc(&root) {
        for m in desc(&root.join(&y)) {
            for d in desc(&root.join(&y).join(&m)) {
                if seen >= days {
                    return out;
                }
                seen += 1;
                let dir = root.join(&y).join(&m).join(&d);
                let Ok(rd) = std::fs::read_dir(&dir) else {
                    continue;
                };
                for e in rd.flatten() {
                    let Ok(n) = e.file_name().into_string() else {
                        continue;
                    };
                    if !n.ends_with(".jsonl") {
                        continue;
                    }
                    let file = dir.join(&n);
                    if let Some(mtime) = mtime_ms(&file) {
                        out.push(RolloutFile { file, mtime });
                    }
                }
            }
        }
    }
    out
}

/// Codex keeps no registry per process, so the thread is the rollout in the CLI's folder that was written to most recently
/// since the CLI started. Two Codex CLIs in the same folder at the same time can be told apart only by that.
pub fn codex_thread_of(cwd: &str, since: f64, home: &Path) -> Option<String> {
    let mut best: Option<(String, f64)> = None;
    for r in recent_rollouts(home, 14) {
        if r.mtime < since || best.as_ref().is_some_and(|b| r.mtime <= b.1) {
            continue;
        }
        if let Some(meta) = rollout_meta(&r.file).filter(|m| m.cwd == cwd) {
            best = Some((meta.id, r.mtime));
        }
    }
    best.map(|b| b.0)
}

/// Finds a Claude Code or Codex CLI running under a terminal and the agent session it is on.
pub fn detect_agent(root: i32, all: &HashMap<i32, Proc>) -> Option<Found> {
    let mut boot: Option<f64> = None;
    let claude = claude_home();
    for p in descendants(all, root) {
        let args = argv(p.pid);
        let access = access_of(&args);
        if let Some(r) = claude_session_of(&p, &claude) {
            return Some(Found {
                driver: ChatDriver::Claude,
                ref_: r,
                access,
                home: None,
            });
        }
        if !is_codex(&p, &args) {
            continue;
        }
        let Ok(cwd) = std::fs::read_link(format!("/proc/{}/cwd", p.pid)) else {
            continue;
        };
        let home = env_of(p.pid, "CODEX_HOME").map_or_else(codex_home, PathBuf::from);
        let b = *boot.get_or_insert_with(boot_ms);
        if let Some(r) = codex_thread_of(
            &cwd.to_string_lossy(),
            b + p.ticks as f64 * TICK_MS - 2000.0,
            &home,
        ) {
            return Some(Found {
                driver: ChatDriver::Codex,
                ref_: r,
                access,
                home: Some(home),
            });
        }
    }
    None
}

/// A thread's rollout. Thread ids are UUIDv7, so the folder of the day it was made is tried before a wider search.
pub fn codex_rollout(ref_: &str, home: &Path) -> Option<PathBuf> {
    let suffix = format!("-{ref_}.jsonl");
    let hex: String = ref_
        .replace('-', "")
        .chars()
        .take(12)
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    let ms = i64::from_str_radix(&hex, 16).ok().filter(|&m| m > 0);
    if let Some(ms) = ms {
        for off in [0i64, -86_400_000, 86_400_000] {
            let Some(d) = Local.timestamp_millis_opt(ms + off).single() else {
                continue;
            };
            let dir = home
                .join("sessions")
                .join(d.year().to_string())
                .join(format!("{:02}", d.month()))
                .join(format!("{:02}", d.day()));
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut names: Vec<String> = rd
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .collect();
            names.sort();
            if let Some(n) = names.into_iter().find(|f| f.ends_with(&suffix)) {
                return Some(dir.join(n));
            }
        }
    }
    recent_rollouts(home, 60)
        .into_iter()
        .find(|r| r.file.to_string_lossy().ends_with(&suffix))
        .map(|r| r.file)
}
