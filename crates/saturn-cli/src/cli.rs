use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use saturn_base::config::load_config;
use saturn_base::pair::{local_only, pair_link, reach_url};
use saturn_base::paths::{Paths, normalize, paths};
use saturn_base::protocol::{
    Build, Hello, ImportResult, InstallMethod, Project, RuneRun, Session, SessionHit, SettleResult,
    TestRun, TestStatus, UpdateJobState, UpdateStatus, Usage, WikiStatus,
};
use saturn_base::token::read_token;
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

use crate::client::{ClientState, SaturnClient};
use crate::mcp::serve_mcp;

pub const HELP: &str = "saturn — terminal-first workspace

usage:
  saturn desktop [--rune | --legacy]      launch the preferred desktop
  saturn desktop --status | --check | --set-default rune|legacy
  saturn daemon [--host H] [--port P] [--no-rune]
                                         run saturnd in the foreground
  saturn rune status|list|reload|check|help         inspect or reload personal scripts
  saturn rune run <id> --session <id>    run a command in a specific session
  saturn package list|inspect <id>       inspect Rune packages on this machine
  saturn package install|upgrade|enable|disable|uninstall <id> [--approve HASH]
  saturn package profile standard|minimal [--approve HASH]
  saturn package run <id> <command> [--workspace ID] [--args JSON]
  saturn package storage list           inspect managed stores and backups
  saturn provider list [--refresh]       list agents and their available models
  saturn provider check <id> [--cases FILE]  test a Rune adapter without launching its CLI
  saturn workflow list|reload           inspect orchestration packages
  saturn workflow run|preview <id> --session <id> --prompt <text> [--worktree]
  saturn workflow get|cancel|resume <run-id> or runs --session <id>
  saturn status                          daemon, machine and plan usage
  saturn projects                        list projects
  saturn add <dir...> [--name N]         add a project with one or more repos
  saturn ls [--archived]                 list sessions
  saturn search <words> [-p project]     search all sessions, including settled ones
  saturn settle [id] [--notes TEXT] [--dry-run]
                                         preview or save a wiki summary and archive this session
  saturn import t3 [--dry-run] [--from FILE]
                                         bring over T3 Code's threads; T3 itself is only read
  saturn new [-a agent] [-m model] [-p project] [-b branch] <prompt>
  saturn shell [-p project] [-b branch]  open a shell session
  saturn open <file[:line]>              open a file in the editor (inside a session)
  saturn test [name]                     run a test from saturn.toml (inside a session)
  saturn config suggest [-p project]     print a suggested saturn.toml
  saturn usage                           plan limits and machine stats
  saturn usage limits                    JSON plan windows and remaining percentages
  saturn usage tokens|cost [--since YYYY-MM-DD] [--until YYYY-MM-DD]
                                         daily JSON by provider and model (UTC)
  saturn wiki status|sync|maintain
  saturn wiki setup <dir> [--remote URL] [--sync-at HH:MM] [--maintainer CMD] [--maintainer-at HH:MM]
  saturn token                           print the URL and token for remote clients
  saturn pair [--url URL]                QR code that pairs the phone app with this saturnd
  saturn update                          which build runs, and what is new on its channel
  saturn update <channel>                install nightly, stable, main, pr <n> or branch <name>, then restart saturnd
  saturn update --rollback               go back to the install before the last one
  saturn update --agent <name>           update an agent CLI (claude, codex, pi, gemini, opencode)
  saturn mcp [--parent id]               serve this session's selected MCP profile over stdio
  saturn mcp profile inspect|set|reset|role|reset-role|decide [--parent id]

env: SATURN_URL and SATURN_TOKEN point the CLI at another machine.";

/// What the CLI reads from its environment, so tests can run it without touching the real one.
#[derive(Clone, Debug)]
pub struct Ctx {
    pub paths: Paths,
    /// SATURN_URL
    pub url: Option<String>,
    /// SATURN_TOKEN
    pub token: Option<String>,
    /// SATURN_SESSION
    pub session: Option<String>,
    pub cwd: String,
}

impl Ctx {
    pub fn from_env() -> Self {
        Self {
            paths: paths(),
            url: std::env::var("SATURN_URL").ok(),
            token: std::env::var("SATURN_TOKEN").ok(),
            session: std::env::var("SATURN_SESSION").ok(),
            cwd: std::env::current_dir()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "/".into()),
        }
    }

    fn resolve(&self, p: &str) -> String {
        if p.starts_with('/') {
            normalize(Path::new(p))
        } else {
            normalize(&Path::new(&self.cwd).join(p))
        }
    }

    fn need_session(&self) -> anyhow::Result<String> {
        self.session
            .clone()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!("run this inside a Saturn session (SATURN_SESSION is not set)")
            })
    }
}

/// The arguments after the command. Flags are taken out as they are read, so what is left are the positionals.
#[derive(Clone, Debug, PartialEq)]
pub struct Args(pub Vec<String>);

impl Args {
    /// The value after the first of `names` found, removing both. A flag given last has no value.
    pub fn opt(&mut self, names: &[&str]) -> Option<String> {
        for n in names {
            if let Some(i) = self.0.iter().position(|a| a == n) {
                let v = self.0.get(i + 1).cloned();
                let end = (i + 2).min(self.0.len());
                self.0.drain(i..end);
                return v;
            }
        }
        None
    }

    pub fn has(&mut self, name: &str) -> bool {
        match self.0.iter().position(|a| a == name) {
            Some(i) => {
                self.0.remove(i);
                true
            }
            None => false,
        }
    }

    pub fn shift(&mut self) -> Option<String> {
        if self.0.is_empty() {
            None
        } else {
            Some(self.0.remove(0))
        }
    }

    pub fn first(&self) -> Option<&str> {
        self.0.first().map(String::as_str)
    }

    pub fn joined(&self) -> String {
        self.0.join(" ")
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Math.round: halves go up.
fn js_round(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}

/// Number#toFixed: an exact tie rounds away from zero, where Rust's formatting rounds to even.
pub fn to_fixed(x: f64, digits: usize) -> String {
    let scale = 10f64.powi(digits as i32);
    let y = x.abs() * scale;
    if y.fract() == 0.5 && y / scale == x.abs() {
        let up = (y.floor() + 1.0) / scale;
        return format!("{}{up:.digits$}", if x < 0.0 { "-" } else { "" });
    }
    format!("{x:.digits$}")
}

fn pad_end(s: &str, n: usize) -> String {
    let len = s.chars().count();
    if len >= n {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(n - len))
    }
}

fn pad_start(s: &str, n: usize) -> String {
    let len = s.chars().count();
    if len >= n {
        s.to_string()
    } else {
        format!("{}{s}", " ".repeat(n - len))
    }
}

pub fn ago(ms: i64, now: i64) -> String {
    let s = js_round((now - ms) as f64 / 1000.0);
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m", js_round(s as f64 / 60.0))
    } else if s < 86400 {
        format!("{}h", js_round(s as f64 / 3600.0))
    } else {
        format!("{}d", js_round(s as f64 / 86400.0))
    }
}

pub fn until(ms: i64, now: i64) -> String {
    let m = js_round((ms - now) as f64 / 60000.0).max(0);
    if m >= 60 * 24 {
        format!("{}d {}h", m / 1440, (m % 1440) / 60)
    } else if m >= 60 {
        format!("{}h {}m", m / 60, m % 60)
    } else {
        format!("{m}m")
    }
}

pub fn bar(pct: f64, width: usize) -> String {
    let pct = if pct.is_nan() {
        0.0
    } else {
        pct.clamp(0.0, 100.0)
    };
    let n = (js_round(pct / 100.0 * width as f64).max(0) as usize).min(width);
    format!("{}{}", "█".repeat(n), "░".repeat(width - n))
}

pub fn gb(b: u64) -> String {
    format!("{} GB", to_fixed(b as f64 / 1024f64.powi(3), 1))
}

pub fn usage_lines(u: &Usage, now: i64) -> Vec<String> {
    let name = u
        .plans
        .iter()
        .map(|p| p.label.chars().count())
        .fold(7, usize::max);
    let span = u
        .plans
        .iter()
        .flat_map(|p| p.windows.iter().map(|w| w.label.chars().count()))
        .fold(12, usize::max);
    let mut out = Vec::new();
    if u.plans.is_empty() {
        out.push("No plan limits reported.".into());
    }
    for p in &u.plans {
        if let Some(e) = p.error.as_deref().filter(|e| !e.is_empty()) {
            out.push(format!("{} {e}", pad_end(&p.label, name)));
        } else if p.windows.is_empty() {
            out.push(format!("{} No usage reported.",pad_end(&p.label,name)));
        }
        if let Some(billing) = p.billing_notice() {
            out.push(format!("{} {billing}", pad_end(&p.label, name)));
        }
        for w in &p.windows {
            use saturn_base::meter::WindowState;
            let status=w.state_at(now);
            if status!=WindowState::Current {
                let message=if status==WindowState::Expired {"window expired"}else{"usage unavailable"};
                out.push(format!("{} {} {message}",pad_end(&p.label,name),pad_end(&w.label,span)));
                continue;
            }
            let reset = w
                .resets_at
                .filter(|r| *r != 0)
                .map(|r| format!("  resets in {}", until(r, now)))
                .unwrap_or_default();
            out.push(format!(
                "{} {} {} {}%{reset}",
                pad_end(&p.label, name),
                pad_end(&w.label, span),
                bar(w.used, 20),
                pad_start(&js_round(w.used).to_string(), 3)
            ));
        }
    }
    let m = &u.machine;
    out.push(format!(
        "{}: cpu {}% · ram {} / {} · load {} · {} agents, {} sessions",
        m.name,
        to_fixed(m.cpu, 0),
        gb(m.mem_used),
        gb(m.mem_total),
        to_fixed(m.load[0], 2),
        m.agents,
        m.sessions
    ));
    for g in &m.gpus {
        let watts = g
            .power
            .map(|w| format!(" · {} W", to_fixed(w, 0)))
            .unwrap_or_default();
        out.push(format!(
            "{}: {}% · {} / {}{watts}",
            g.name,
            to_fixed(g.util, 0),
            gb(g.mem_used),
            gb(g.mem_total)
        ));
    }
    if let Some(w) = m.power {
        out.push(format!("power: {} W", to_fixed(w, 0)));
    }
    out
}

pub fn wiki_lines(w: &WikiStatus, now: i64) -> Vec<String> {
    let Some(path) = w.path.as_deref().filter(|p| !p.is_empty()) else {
        return vec!["no wiki set up. Run: saturn wiki setup ~/wiki".into()];
    };
    let last_sync = w
        .sync
        .last_run
        .filter(|t| *t != 0)
        .map(|t| {
            format!(
                " · last {} ago: {}",
                ago(t, now),
                w.sync.last_result.as_deref().unwrap_or("null")
            )
        })
        .unwrap_or_default();
    let last_maint = w
        .maintainer
        .last_run
        .filter(|t| *t != 0)
        .map(|t| format!(" · last {} ago", ago(t, now)))
        .unwrap_or_default();
    let sync_at = w
        .sync
        .at
        .as_deref()
        .filter(|a| !a.is_empty())
        .map_or("manual".to_string(), |a| format!("daily at {a}"));
    let maint_at = w
        .maintainer
        .at
        .as_deref()
        .filter(|a| !a.is_empty())
        .map(|a| format!(" at {a}"))
        .unwrap_or_default();
    vec![
        format!(
            "wiki       {path}{}{}",
            if w.exists { "" } else { " (missing)" },
            if w.is_git { " · git" } else { "" }
        ),
        format!("remote     {}", w.remote.as_deref().unwrap_or("none")),
        format!("sync       {sync_at}{last_sync}"),
        format!(
            "maintainer {}{maint_at}{last_maint}",
            w.maintainer.run.as_deref().unwrap_or("none")
        ),
    ]
}

pub fn run_lines(r: &TestRun) -> Vec<String> {
    let icon = match r.status {
        TestStatus::Passed => "✓",
        TestStatus::Running => "…",
        _ => "✗",
    };
    let secs = r
        .ended_at
        .filter(|e| *e != 0)
        .map(|e| format!(" in {}s", to_fixed((e - r.started_at) as f64 / 1000.0, 1)))
        .unwrap_or_default();
    let mut out = vec![format!(
        "{icon} {}: {} passed, {} failed, {} skipped{secs}",
        r.name, r.passed, r.failed, r.skipped
    )];
    for f in &r.failures {
        let at = f
            .file
            .as_deref()
            .filter(|f| !f.is_empty())
            .map_or("?".to_string(), |file| {
                format!("{file}:{}", f.line.unwrap_or(1))
            });
        out.push(format!("  {at}  {}", f.name));
        if !f.message.is_empty() {
            out.push(format!("    {}", f.message));
        }
    }
    out
}

pub fn project_line(p: &Project) -> String {
    format!(
        "{} {}  {}",
        pad_end(&p.name, 20),
        p.id,
        p.repos
            .iter()
            .map(|r| r.path.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn place(names: &HashMap<String, String>, s: &Session) -> String {
    let branch = s
        .branch
        .as_deref()
        .filter(|b| !b.is_empty())
        .map(|b| format!("@{b}"))
        .unwrap_or_default();
    let none = if s.project_id == "orchestrator" {
        "orchestrator"
    } else {
        "?"
    };
    format!(
        "{}{branch}",
        names.get(&s.project_id).map_or(none, String::as_str)
    )
}

pub fn session_line(names: &HashMap<String, String>, s: &Session) -> String {
    format!(
        "{}  {} {} {} {}",
        s.id,
        pad_end(s.status.as_str(), 7),
        pad_end(s.kind.as_str(), 7),
        pad_end(&place(names, s), 28),
        s.title
    )
}

static JS_SPACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]+").unwrap()
});

pub fn hit_lines(names: &HashMap<String, String>, h: &SessionHit) -> Vec<String> {
    let s = &h.session;
    let state = if s.settled_at.is_some_and(|t| t != 0) {
        "settled"
    } else if s.archived {
        "archived"
    } else {
        s.status.as_str()
    };
    let mut out = vec![format!(
        "{}  {} {} {}",
        s.id,
        pad_end(state, 8),
        pad_end(&place(names, s), 28),
        s.title
    )];
    if let Some(snippet) = h.snippet.as_deref().filter(|x| !x.is_empty()) {
        out.push(format!(
            "          {}",
            JS_SPACE
                .replace_all(snippet, " ")
                .replace('\u{1}', "\x1b[1m")
                .replace('\u{2}', "\x1b[0m")
        ));
    }
    if let Some(p) = s.summary_path.as_deref().filter(|p| !p.is_empty()) {
        out.push(format!("          {p}"));
    }
    out
}

pub fn find_project(list: &[Project], name: Option<&str>, cwd: &str) -> anyhow::Result<Project> {
    if let Some(name) = name.filter(|n| !n.is_empty()) {
        return list
            .iter()
            .find(|x| x.id == name || x.name == name)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("no project called {name}"));
    }
    if let Some(p) = list.iter().find(|p| {
        p.repos
            .iter()
            .any(|r| cwd == r.path || cwd.starts_with(&format!("{}/", r.path)))
    }) {
        return Ok(p.clone());
    }
    if list.len() == 1 {
        return Ok(list[0].clone());
    }
    anyhow::bail!("which project? pass -p <name>")
}

static TARGET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.*?)(?::(\d+))?(?::\d+)?$").unwrap());

/// "src/a.ts:12:3" → ("src/a.ts", Some(12)); the column is dropped.
pub fn parse_target(target: &str) -> (String, Option<u64>) {
    match TARGET.captures(target) {
        Some(m) => (
            m.get(1).map_or("", |x| x.as_str()).to_string(),
            m.get(2).and_then(|x| x.as_str().parse().ok()),
        ),
        None => (target.to_string(), None),
    }
}

/// Puts each Some value under its key and leaves None out, as JSON.stringify drops undefined.
fn params(pairs: &[(&str, Option<Value>)]) -> Value {
    let mut m = Map::new();
    for (k, v) in pairs {
        if let Some(v) = v {
            m.insert((*k).into(), v.clone());
        }
    }
    Value::Object(m)
}

fn some(s: Option<String>) -> Option<Value> {
    s.map(Value::from)
}

macro_rules! say {
    ($out:expr, $($t:tt)*) => {
        let _ = writeln!($out, $($t)*);
    };
}

fn say_all(out: &mut (dyn Write + Send), lines: Vec<String>) {
    for l in lines {
        say!(out, "{l}");
    }
}

async fn connect(ctx: &Ctx) -> anyhow::Result<SaturnClient> {
    let url = match &ctx.url {
        Some(u) => u.clone(),
        None => format!("ws://127.0.0.1:{}", load_config(&ctx.paths.config)?.port),
    };
    let token = ctx.token.clone().or_else(|| read_token(&ctx.paths));
    let c = SaturnClient::new(&url, token.as_deref(), false)?;
    if c.connect().await.is_err() {
        anyhow::bail!("saturnd is not running at {url}. Start it with: saturn daemon");
    }
    Ok(c)
}

/// Where another device reaches this saturnd, and its token.
fn remote(ctx: &Ctx) -> anyhow::Result<(String, String)> {
    let cfg = load_config(&ctx.paths.config)?;
    let token = read_token(&ctx.paths)
        .ok_or_else(|| anyhow::anyhow!("no token yet. Start saturnd once first."))?;
    Ok((reach_url(&cfg.host, cfg.port), token))
}

/// saturnd is its own binary; `saturn daemon` runs the one next to this one, or the one on PATH.
fn daemon(args: Args) -> anyhow::Result<i32> {
    use std::os::unix::process::CommandExt;
    let beside: Option<PathBuf> = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("saturnd")))
        .filter(|p| p.exists());
    let bin = beside.unwrap_or_else(|| PathBuf::from("saturnd"));
    let err = std::process::Command::new(&bin).args(&args.0).exec();
    anyhow::bail!("could not start {}: {err}", bin.display())
}

/// Runs one CLI invocation. `argv` is without the program name. Returns the exit code; an error is printed by the
/// caller as "saturn: <message>" with exit code 1.
pub async fn run(
    argv: Vec<String>,
    ctx: &Ctx,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<i32> {
    let mut args = Args(argv);
    let cmd = args.shift();
    let Some(cmd) = cmd.filter(|c| !matches!(c.as_str(), "" | "help" | "-h" | "--help")) else {
        say!(out, "{HELP}");
        return Ok(0);
    };
    match cmd.as_str() {
        "daemon" => return daemon(args),
        "package" if args.first()==Some("new") => {
            let [_,id,rest @ ..]=args.0.as_slice() else{anyhow::bail!("saturn package new <id> [panel|storage|planner|component|workflow|mcp|provider]")};
            let kind=match rest{[]=>"panel",[kind]=>kind.as_str(),_=>anyhow::bail!("Expected one package template")};
            let folder=saturn_tools::starter::create(&ctx.paths.config,id,kind)?;
            say!(out,"{}",folder.display());
            return Ok(0);
        }
        "desktop" => return crate::desktop::run(args.0, ctx, out),
        "token" => {
            let (url, token) = remote(ctx)?;
            say!(out, "url   {url}\ntoken {token}");
            return Ok(0);
        }
        "pair" => {
            let (default, token) = remote(ctx)?;
            let url = args.opt(&["--url"]).unwrap_or(default);
            let link = pair_link(&url, &token);
            let qr = qrcode::QrCode::new(link.as_bytes())?
                .render::<qrcode::render::unicode::Dense1x2>()
                .dark_color(qrcode::render::unicode::Dense1x2::Light)
                .light_color(qrcode::render::unicode::Dense1x2::Dark)
                .quiet_zone(true)
                .build();
            say!(
                out,
                "{qr}\nScan it with the Saturn app, or open this on the phone:\n{link}"
            );
            if local_only(&url) {
                say!(
                    out,
                    "\nnote: {url} only works on this machine. Set host under [daemon] in config.toml to an address the phone reaches, such as this machine's Tailscale address, or pass --url."
                );
            }
            return Ok(0);
        }
        "update" if args.has("--apply-rollback") => {
            saturn_base::update::rollback(&ctx.paths)?;
            return Ok(0);
        }
        "update" if args.first() == Some("--apply") => {
            args.shift();
            let ch = saturn_base::update::Channel::parse(&args.joined())?;
            let raw = saturn_base::config::read_raw(&ctx.paths.config).unwrap_or_default();
            let repo = saturn_base::update::update_settings(&raw).repo;
            saturn_base::update::apply(&ctx.paths, &repo, &ch)?;
            return Ok(0);
        }
        "update" => return update(&mut args, ctx, out).await,
        "mcp" => {
            let parent = args
                .opt(&["--parent"])
                .or_else(|| ctx.session.clone())
                .ok_or_else(|| {
                    anyhow::anyhow!("saturn mcp runs inside a session, or with --parent <id>")
                })?;
            let c = connect(ctx).await?;
            if args.first() == Some("profile") {
                args.shift();
                let result = crate::mcp::command(&args.0, &parent, &c, out).await;
                c.close();
                return result;
            }
            let r = serve_mcp(
                &c,
                &parent,
                tokio::io::BufReader::new(tokio::io::stdin()),
                tokio::io::stdout(),
            )
            .await;
            c.close();
            r?;
            return Ok(0);
        }
        _ => {}
    }

    let c = connect(ctx).await?;
    let r = command(&cmd, &mut args, ctx, &c, out).await;
    c.close();
    r
}

/// "pr 12" and "branch x" as the channel keys config.toml keeps.
fn channel_arg(words: &[String]) -> Option<String> {
    match words {
        [] => None,
        [kind, rest] if kind == "pr" => Some(format!("pr:{rest}")),
        [kind, rest] if kind == "branch" => Some(format!("branch:{rest}")),
        _ => Some(words.join(" ")),
    }
}

fn short(commit: &str) -> &str {
    &commit[..commit.len().min(9)]
}

fn build_line(b: &Build) -> String {
    let dirty = if b.dirty {
        " (with uncommitted changes)"
    } else {
        ""
    };
    match &b.channel {
        Some(ch) => format!("{}{dirty} from {ch}", short(&b.commit)),
        None => format!("{}{dirty}", short(&b.commit)),
    }
}

pub fn update_lines(s: &UpdateStatus) -> Vec<String> {
    let mut out = vec![format!(
        "Saturn {} · channel {}",
        s.current
            .as_ref()
            .map(build_line)
            .unwrap_or_else(|| "(not an installed build)".into()),
        s.channel
    )];
    if let Some(e) = &s.error {
        out.push(format!("  {e}"));
    } else if let Some(l) = &s.latest {
        if s.available {
            out.push(format!(
                "  update: {} ({} new commits)",
                short(&l.commit),
                s.changes.len()
            ));
            out.extend(
                s.changes
                    .iter()
                    .take(10)
                    .map(|c| format!("    {} {}", short(&c.commit), c.subject)),
            );
        } else {
            out.push("  up to date".into());
        }
    }
    if let Some(j) = &s.job {
        let what = if j.rollback {
            "rollback".to_string()
        } else {
            j.channel.clone().unwrap_or_default()
        };
        let state = match j.state {
            UpdateJobState::Running => "running".to_string(),
            UpdateJobState::Installed if j.restarted => "installed".to_string(),
            UpdateJobState::Installed => "installed; restart saturnd to switch".to_string(),
            UpdateJobState::Failed => format!("failed: {}", j.error.clone().unwrap_or_default()),
        };
        out.push(format!("  last update ({what}): {state}"));
    }
    if let Some(p) = &s.previous {
        out.push(format!("  --rollback goes back to {}", build_line(p)));
    }
    for a in &s.agents {
        let have = a.current.as_deref().unwrap_or("?");
        let line = match (&a.latest, a.available, a.method) {
            (Some(l), true, InstallMethod::Nix) => {
                format!("{have} → {l} (from Nix; update it in your Nix config)")
            }
            (Some(l), true, _) => format!("{have} → {l}: saturn update --agent {}", a.name),
            _ => have.to_string(),
        };
        out.push(format!("{:<10} {line}", a.name));
    }
    out
}

/// Asks saturnd for the status, or starts an update and follows it until saturnd restarts.
async fn update(args: &mut Args, ctx: &Ctx, out: &mut (dyn Write + Send)) -> anyhow::Result<i32> {
    let rollback = args.has("--rollback");
    let agent = args.opt(&["--agent"]);
    let channel = channel_arg(&args.0);
    let c = connect(ctx).await?;
    if let Some(name) = agent {
        c.call("update.agent", json!({ "name": name })).await?;
        say!(out, "Updating {name}…");
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            let s: UpdateStatus = c.call_as("update.status", json!({})).await?;
            let Some(a) = s.agents.iter().find(|a| a.name == name) else {
                break;
            };
            if !a.updating {
                match &a.error {
                    Some(e) => anyhow::bail!("{e}"),
                    None => {
                        say!(out, "{name} is at {}", a.current.as_deref().unwrap_or("?"));
                    }
                }
                break;
            }
        }
        c.close();
        return Ok(0);
    }
    if !rollback && channel.is_none() {
        let s: UpdateStatus = c.call_as("update.status", json!({ "check": true })).await?;
        say_all(out, update_lines(&s));
        c.close();
        return Ok(0);
    }
    let started = if rollback {
        c.call_as::<UpdateStatus>("update.rollback", json!({}))
            .await
    } else {
        c.call_as::<UpdateStatus>("update.run", json!({ "channel": channel }))
            .await
    };
    started?;
    say!(
        out,
        "{}",
        if rollback {
            "Going back to the previous build…"
        } else {
            "Updating…"
        }
    );
    let mut last = String::new();
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let Ok(s) = c.call_as::<UpdateStatus>("update.status", json!({})).await else {
            say!(
                out,
                "saturnd is restarting; `saturn update` shows the result."
            );
            break;
        };
        if let Some(l) = s.log.last().filter(|l| **l != last) {
            say!(out, "{l}");
            last = l.clone();
        }
        match s.job.map(|j| j.state) {
            Some(UpdateJobState::Running) | None => {}
            Some(UpdateJobState::Failed) => anyhow::bail!("the update failed; see the log above"),
            Some(UpdateJobState::Installed) => break,
        }
    }
    c.close();
    Ok(0)
}

async fn projects(c: &SaturnClient) -> anyhow::Result<Vec<Project>> {
    c.call_as("projects.list", json!({})).await
}

fn names(list: &[Project]) -> HashMap<String, String> {
    list.iter()
        .map(|p| (p.id.clone(), p.name.clone()))
        .collect()
}

async fn command(
    cmd: &str,
    args: &mut Args,
    ctx: &Ctx,
    c: &SaturnClient,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<i32> {
    let now = now_ms();
    match cmd {
        "package" => return crate::packages::command(&args.0, c, out).await,
        "provider" => return crate::packages::provider(&args.0, c, out).await,
        "workflow" => return crate::workflows::command(&args.0, c, out).await,
        "rune" => {
            let session = args.opt(&["--session"]);
            let (method, params) = match (args.0.as_slice(), session) {
                ([op], None) if op == "status" => ("rune.status", json!({})),
                ([op], None) if op == "list" => ("rune.commands", json!({})),
                ([op], None) if op == "reload" => ("rune.reload", json!({})),
                ([op], None) if op == "check" => ("rune.check", json!({})),
                ([op], None) if op == "help" => ("rune.help", json!({})) ,
                ([op, id], Some(sid)) if op == "run" => (
                    "rune.run",
                    serde_json::to_value(RuneRun {
                        desktop: false,
                        id: id.clone(),
                        session_id: sid,
                        revision: None,
                    })?,
                ),
                _ => anyhow::bail!(
                    "usage: saturn rune status|list|reload|check|help or saturn rune run <id> --session <id>"
                ),
            };
            let result = c.call(method, params).await?;
            say!(out, "{}", serde_json::to_string_pretty(&result)?);
            if method == "rune.reload" && result["error"].is_string() {
                return Ok(1);
            }
        }
        "status" => {
            let h: Hello = c.call_as("hello", json!({})).await?;
            say!(
                out,
                "saturnd {} on {} · editor: {}",
                h.version,
                h.machine,
                h.editor
            );
            let u: Usage = c.call_as("usage.get", json!({})).await?;
            say_all(out, usage_lines(&u, now));
        }
        "usage" if !args.0.is_empty() && args.0[0] != "--refresh" => {
            say!(out, "{}", crate::usage::query(c, &args.0).await?);
        }
        "usage" => {
            let u: Usage = c
                .call_as("usage.get", json!({ "refresh": args.has("--refresh") }))
                .await?;
            say_all(out, usage_lines(&u, now));
        }
        "projects" => {
            for p in projects(c).await? {
                say!(out, "{}", project_line(&p));
            }
        }
        "add" => {
            let name = args.opt(&["--name", "-n"]);
            let dirs: Vec<String> = if args.0.is_empty() {
                vec![ctx.cwd.clone()]
            } else {
                args.0.iter().map(|d| ctx.resolve(d)).collect()
            };
            let p: Project = c
                .call_as(
                    "projects.add",
                    params(&[("name", some(name)), ("paths", Some(json!(dirs)))]),
                )
                .await?;
            say!(out, "added {} ({})", p.name, p.id);
        }
        "ls" => {
            let archived = args.has("--archived");
            let names = names(&projects(c).await?);
            let list: Vec<Session> = c
                .call_as("sessions.list", json!({ "archived": archived }))
                .await?;
            for s in &list {
                say!(out, "{}", session_line(&names, s));
            }
        }
        "search" => {
            let pname = args.opt(&["--project", "-p"]).filter(|n| !n.is_empty());
            let list = projects(c).await?;
            let pid = match pname.as_deref() {
                Some(n) => Some(find_project(&list, Some(n), &ctx.cwd)?.id),
                None => None,
            };
            let names = names(&list);
            let hits: Vec<SessionHit> = c
                .call_as(
                    "sessions.search",
                    params(&[
                        ("query", Some(args.joined().into())),
                        ("projectId", some(pid)),
                        ("limit", Some(50.into())),
                    ]),
                )
                .await?;
            for h in &hits {
                say_all(out, hit_lines(&names, h));
            }
        }
        "settle" => {
            let dry_run = args.has("--dry-run");
            let has_notes = args.0.iter().any(|a| a == "--notes");
            let notes = args.opt(&["--notes"]);
            anyhow::ensure!(!has_notes || notes.is_some(), "--notes requires text");
            let sid = match args.0.as_slice() {
                [s] if !s.starts_with('-') => s.clone(),
                [] => ctx.need_session()?,
                _ => anyhow::bail!("usage: saturn settle [id] [--notes TEXT] [--dry-run]"),
            };
            let r: SettleResult = c
                .call_as(
                    "sessions.settle",
                    params(&[
                        ("id", Some(sid.into())),
                        ("notes", some(notes)),
                        ("dryRun", dry_run.then(|| true.into())),
                    ]),
                )
                .await?;
            let writing = if r.summarizer.as_deref().is_some_and(|s| !s.is_empty()) {
                " (summary is being written)"
            } else {
                ""
            };
            if dry_run {
                say!(out, "would settle to {}", r.path);
            } else {
                say!(out, "settled to {}{writing}", r.path);
            }
        }
        "import" => {
            if args.shift().as_deref() != Some("t3") {
                anyhow::bail!("import from where? e.g. saturn import t3 --dry-run");
            }
            let dry_run = args.has("--dry-run");
            let path = match args.0.as_slice() {
                [flag, file] if flag == "--from" && !file.is_empty() && !file.starts_with('-') => {
                    Some(ctx.resolve(file))
                }
                [] => None,
                _ => anyhow::bail!("usage: saturn import t3 [--dry-run] [--from FILE]"),
            };
            let r: ImportResult = c
                .call_as(
                    "import.t3",
                    params(&[("path", some(path)), ("dryRun", Some(dry_run.into()))]),
                )
                .await?;
            say_all(out, import_lines(&r));
        }
        "new" => {
            let agent = args
                .opt(&["--agent", "-a"])
                .unwrap_or_else(|| "claude".into());
            let model = args.opt(&["--model", "-m"]).unwrap_or_default();
            let list = projects(c).await?;
            let project = find_project(&list, args.opt(&["--project", "-p"]).as_deref(), &ctx.cwd)?;
            let branch = args.opt(&["--branch", "-b"]);
            let prompt = args.joined();
            if prompt.is_empty() {
                anyhow::bail!("write a prompt");
            }
            let s: Session = c
                .call_as(
                    "compose.start",
                    params(&[
                        ("projectId", Some(project.id.into())),
                        ("branch", some(branch)),
                        ("agent", Some(agent.into())),
                        ("model", Some(model.into())),
                        ("prompt", Some(prompt.into())),
                    ]),
                )
                .await?;
            say!(out, "started {} ({})", s.title, s.id);
        }
        "shell" => {
            let list = projects(c).await?;
            let project = find_project(&list, args.opt(&["--project", "-p"]).as_deref(), &ctx.cwd)?;
            let s: Session = c
                .call_as(
                    "sessions.create",
                    params(&[
                        ("projectId", Some(project.id.into())),
                        ("branch", some(args.opt(&["--branch", "-b"]))),
                        ("kind", Some("shell".into())),
                    ]),
                )
                .await?;
            say!(out, "opened shell {} in {}", s.id, s.cwd);
        }
        "open" => {
            let target = args
                .first()
                .map(str::to_string)
                .ok_or_else(|| anyhow::anyhow!("which file?"))?;
            let (file, line) = parse_target(&target);
            let s: Session = c.call_as("editor.open", json!({ "sessionId": ctx.need_session()?, "file": ctx.resolve(&file), "line": line })).await?;
            say!(out, "opened {}", s.title);
        }
        "test" => {
            let sid = ctx.need_session()?;
            let name = args.first().unwrap_or("unit").to_string();
            // Listen before starting, so a run that finishes at once is not missed.
            let (tx, mut rx) = mpsc::unbounded_channel::<Option<TestRun>>();
            let closed = tx.clone();
            let _ = c.on("test.changed", move |d| {
                if let Ok(r) = serde_json::from_value::<TestRun>(d.clone()) {
                    let _ = tx.send(Some(r));
                }
            });
            let _ = c.on_state(move |s| {
                if s == ClientState::Closed {
                    let _ = closed.send(None);
                }
            });
            let started: TestRun = c
                .call_as("tests.run", json!({ "sessionId": sid, "name": name }))
                .await?;
            say!(out, "running {name}: {}", started.command);
            let done = loop {
                match rx.recv().await {
                    Some(Some(r)) if r.id == started.id && r.status != TestStatus::Running => {
                        break r;
                    }
                    Some(Some(_)) => {}
                    _ => anyhow::bail!("connection closed"),
                }
            };
            say_all(out, run_lines(&done));
            if done.status != TestStatus::Passed {
                return Ok(1);
            }
        }
        "config" => {
            if args.first() != Some("suggest") {
                anyhow::bail!("usage: saturn config suggest [-p project]");
            }
            let list = projects(c).await?;
            let project = find_project(&list, args.opt(&["--project", "-p"]).as_deref(), &ctx.cwd)?;
            let s: Value = c
                .call("config.suggest", json!({ "projectId": project.id }))
                .await?;
            say!(
                out,
                "# {}\n{}",
                s["path"].as_str().unwrap_or(""),
                s["content"].as_str().unwrap_or("")
            );
        }
        "wiki" => {
            let sub = args.shift().unwrap_or_else(|| "status".into());
            match sub.as_str() {
                "status" | "sync" => {
                    let w: WikiStatus = c.call_as(&format!("wiki.{sub}"), json!({})).await?;
                    say_all(out, wiki_lines(&w, now));
                }
                "maintain" => {
                    let s: Session = c.call_as("wiki.maintain", json!({})).await?;
                    say!(out, "started {}", s.title);
                }
                "setup" => {
                    let remote = args.opt(&["--remote"]);
                    let sync_at = args.opt(&["--sync-at"]);
                    let run = args.opt(&["--maintainer"]);
                    let at = args.opt(&["--maintainer-at"]);
                    let dir = args.first().map(str::to_string).ok_or_else(|| {
                        anyhow::anyhow!("which folder? e.g. saturn wiki setup ~/wiki")
                    })?;
                    let p = params(&[
                        ("path", Some(ctx.resolve(&dir).into())),
                        ("remote", some(remote)),
                        ("syncAt", some(sync_at)),
                        ("maintainerRun", some(run)),
                        ("maintainerAt", some(at)),
                    ]);
                    let w: WikiStatus = c.call_as("wiki.setup", p).await?;
                    say_all(out, wiki_lines(&w, now));
                }
                _ => anyhow::bail!("unknown wiki command {sub}"),
            }
        }
        _ => anyhow::bail!("unknown command {cmd}. Try: saturn help"),
    }
    Ok(0)
}

fn import_lines(r: &ImportResult) -> Vec<String> {
    // External titles and paths must be inert on a terminal, including OSC and newlines.
    let label = |value: &str| value.replace(char::is_control, " ");
    let mut out: Vec<String> = r
        .projects
        .iter()
        .map(|p| {
            let path = p.repos.first().map_or("", |r| r.path.as_str());
            format!("project  {}  {}", label(&p.name), label(path))
        })
        .collect();
    out.extend(r.threads.iter().map(|t| {
        format!(
            "{}  {}  {}  {}{}",
            if t.settled { "settled" } else { "open   " },
            label(&t.project),
            label(&t.agent),
            label(&t.title),
            if t.resumes { "" } else { "  (text only)" }
        )
    }));
    let open = r.threads.iter().filter(|t| !t.settled).count();
    out.push(format!(
        "{} {} {} ({open} open, {} settled), {} already here",
        if r.dry_run {
            "would import"
        } else {
            "imported"
        },
        r.threads.len(),
        if r.threads.len() == 1 { "thread" } else { "threads" },
        r.threads.len() - open,
        r.existing
    ));
    if !r.dry_run && open > 0 {
        out.push(
            "Continue each open thread in one app only: both would write to the same conversation."
                .into(),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Fake, Reply};

    fn a(v: &[&str]) -> Args {
        Args(v.iter().map(|s| s.to_string()).collect())
    }

    fn project(id: &str, name: &str, path: &str) -> Value {
        json!({ "id": id, "name": name, "repos": [{ "name": "app", "path": path }], "wiki": null, "createdAt": 0 })
    }

    fn session(id: &str, over: Value) -> Value {
        let mut s = json!({
            "id": id, "projectId": "p1", "repo": "app", "branch": "main", "cwd": "/x/app", "kind": "agent", "agent": "claude",
            "model": null, "command": ["sh"], "title": "Fix it", "titleLocked": false, "status": "idle", "exitCode": null,
            "archived": false, "createdAt": 0, "lastActivity": 0, "prompt": null, "settledAt": null, "summaryPath": null,
            "view": "terminal", "driver": null, "ref": null, "access": "ask", "parentId": null,
        });
        if let (Some(m), Value::Object(o)) = (s.as_object_mut(), over) {
            m.extend(o);
        }
        s
    }

    fn test_run(status: &str) -> Value {
        json!({
            "id": "r1", "sessionId": "s1", "name": "unit", "command": "pnpm test", "cwd": "/x/app", "status": status,
            "startedAt": 1000, "endedAt": if status == "running" { Value::Null } else { json!(3500) },
            "passed": 4, "failed": 1, "skipped": 0, "output": "",
            "failures": [{ "name": "limits", "file": "src/a.ts", "line": 3, "col": null, "message": "boom" }, { "name": "x", "file": null, "line": null, "col": null, "message": "" }],
        })
    }

    fn wiki_status() -> Value {
        json!({
            "path": "/w", "exists": true, "isGit": true, "remote": null, "projectId": "wiki",
            "sync": { "at": "03:30", "lastRun": null, "lastResult": null },
            "maintainer": { "run": "claude -p {prompt}", "at": "03:00", "lastRun": null, "lastSession": null },
        })
    }

    async fn daemon() -> Fake {
        Fake::start("tok", |method, p| match method {
            "rune.run" => Reply::ok(json!({"message":p["sessionId"]})),
            "rune.reload" => Reply::ok(json!({"error":"bad edit"})),
            "projects.list" => Reply::ok(json!([project("p1", "demo", "/x/app"), project("p2", "other", "/y")])),
            "projects.add" => Reply::ok(project("p3", p["name"].as_str().unwrap_or("x"), "/z")),
            "sessions.list" => Reply::ok(json!([session("s1", json!({})), session("s2", json!({ "projectId": "gone", "branch": null, "status": "running", "kind": "shell", "title": "zsh" }))])),
            "sessions.search" => Reply::ok(json!([
                { "session": session("s1", json!({ "settledAt": 5, "summaryPath": "/w/projects/demo/sessions/a.md" })), "snippet": "the \u{1}token\u{2}\n  bucket" },
                { "session": session("s2", json!({ "archived": true })), "snippet": null },
            ])),
            "import.t3" => Reply::ok(json!({
                "dryRun":p["dryRun"], "source":p["path"], "existing":2, "projects":[],
                "threads":[{"id":"t3-first","title":"Moved\n\u{1b}[2J","project":"demo","agent":"claude","settled":true,"resumes":false}]
            })),
            "sessions.settle" => Reply::ok(json!({ "session": session("s1", json!({})), "path": "/w/a.md", "summarizer": "claude" })),
            "compose.start" | "editor.open" | "wiki.maintain" => Reply::ok(session("s9", json!({ "title": "New one" }))),
            "sessions.create" => Reply::ok(session("s8", json!({ "kind": "shell", "cwd": "/x/app" }))),
            "tests.run" => Reply::ok(test_run("running")).event("test.changed", json!({ "id": "other" })).event("test.changed", test_run(if p["name"] == "passed" { "passed" } else { "failed" })),
            "config.suggest" => Reply::ok(json!({ "path": "/x/app/saturn.toml", "content": "[commands]" })),
            "wiki.status" | "wiki.sync" | "wiki.setup" => Reply::ok(wiki_status()),
            "hello" => Reply::ok(json!({ "protocol": 1, "version": "0.1.0", "machine": "box", "home": "/home/u", "editor": "nvim" })),
            "usage.spend" => Reply::ok(json!([{"agent":"codex","model":"gpt-6.2-sol","hour":0,"turns":1,"input":100,"output":50,"cacheRead":800,"cacheWrite":100,"cost":null,"unpriced":1}])),
            "usage.get" => Reply::ok(json!({
                "plans": [
                    { "provider": "claude", "label": "Claude", "source": "api", "windows": [{ "label": "5h", "used": 12.5, "resetsAt": null }], "error": null, "fetchedAt": 0 },
                    { "provider": "codex", "label": "Codex", "source": "api", "windows": [], "error": "not signed in", "fetchedAt": 0 },
                ],
                "machine": { "name": "box", "platform": "linux", "cpu": 12.5, "memUsed": 4294967296u64, "memTotal": 17179869184u64, "load": [0.5, 0.0, 0.0], "agents": 2, "sessions": 5, "uptime": 1.0, "gpus": [{ "name": "RTX 3090", "util": 41.0, "memUsed": 2147483648u64, "memTotal": 25769803776u64, "power": 124.2 }], "power": 266.0 },
            })),
            _ => Reply::err(format!("unknown method {method}")),
        })
        .await
    }

    fn ctx(fake: &Fake, dir: &Path) -> Ctx {
        Ctx {
            paths: Paths {
                config: dir.join("config"),
                state: dir.join("state"),
                data: dir.join("data"),
            },
            url: Some(fake.url()),
            token: Some("tok".into()),
            session: Some("s1".into()),
            cwd: "/x/app/src".into(),
        }
    }

    #[test]
    fn update_takes_channels_as_words() {
        let w = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(channel_arg(&[]), None);
        assert_eq!(channel_arg(&w("pr 12")).as_deref(), Some("pr:12"));
        assert_eq!(
            channel_arg(&w("branch fix/x")).as_deref(),
            Some("branch:fix/x")
        );
        assert_eq!(channel_arg(&w("nightly")).as_deref(), Some("nightly"));
    }

    #[test]
    fn update_status_reads_as_lines() {
        let build = |c: &str, ch: Option<&str>| Build {
            commit: c.into(),
            time: Some(1),
            dirty: false,
            channel: ch.map(Into::into),
        };
        let s = UpdateStatus {
            channel: "nightly".into(),
            repo: "r".into(),
            current: Some(build("aaaaaaaaaaaa", Some("nightly"))),
            latest: Some(build("bbbbbbbbbbbb", None)),
            available: true,
            changes: vec![saturn_base::protocol::Change {
                commit: "bbbbbbbbbbbb".into(),
                time: 2,
                subject: "Add a thing".into(),
            }],
            previous: Some(build("cccccccccccc", Some("main"))),
            checked: Some(3),
            checking: false,
            error: None,
            job: None,
            log: vec![],
            agents: vec![saturn_base::protocol::AgentUpdate {
                name: "claude".into(),
                path: "/b/claude".into(),
                current: Some("2.1.0".into()),
                latest: Some("2.2.0".into()),
                available: true,
                method: InstallMethod::SelfUpdate,
                command: Some("/b/claude update".into()),
                updating: false,
                error: None,
            }],
        };
        assert_eq!(
            update_lines(&s).join("\n"),
            "Saturn aaaaaaaaa from nightly · channel nightly\n  update: bbbbbbbbb (1 new commits)\n    bbbbbbbbb Add a thing\n  --rollback goes back to ccccccccc from main\nclaude     2.1.0 → 2.2.0: saturn update --agent claude"
        );
    }

    async fn saturn(ctx: &Ctx, argv: &[&str]) -> (anyhow::Result<i32>, String) {
        let mut out: Vec<u8> = Vec::new();
        let r = run(argv.iter().map(|s| s.to_string()).collect(), ctx, &mut out).await;
        (r, String::from_utf8(out).unwrap())
    }

    #[test]
    fn takes_flags_out_of_the_arguments() {
        let mut x = a(&["-p", "demo", "fix", "--archived", "it", "-b"]);
        assert_eq!(x.opt(&["--project", "-p"]), Some("demo".into()));
        assert!(x.has("--archived"));
        assert!(!x.has("--archived"));
        assert_eq!(x.opt(&["--branch", "-b"]), None);
        assert_eq!(x.joined(), "fix it");
        assert_eq!(x.opt(&["-n"]), None);
        assert_eq!(x.shift(), Some("fix".into()));
        assert_eq!(x.first(), Some("it"));
        let mut y = a(&["--name", "x", "--name", "y"]);
        assert_eq!(y.opt(&["--name", "-n"]), Some("x".into()));
        assert_eq!(y.0, ["--name", "y"]);
    }

    #[test]
    fn formats_numbers_like_js() {
        assert_eq!(to_fixed(2.5, 0), "3");
        assert_eq!(to_fixed(0.25, 1), "0.3");
        assert_eq!(to_fixed(1.005, 2), "1.00");
        assert_eq!(to_fixed(-2.5, 0), "-3");
        assert_eq!(to_fixed(0.5, 2), "0.50");
        assert_eq!(gb(4294967296), "4.0 GB");
        assert_eq!(bar(50.0, 10), "█████░░░░░");
        assert_eq!(bar(150.0, 4), "████");
        assert_eq!(bar(-3.0, 4), "░░░░");
        let now = 10_000_000_000;
        assert_eq!(ago(now - 59_000, now), "59s");
        assert_eq!(ago(now - 90_000, now), "2m");
        assert_eq!(ago(now - 2 * 3_600_000, now), "2h");
        assert_eq!(ago(now - 3 * 86_400_000, now), "3d");
        assert_eq!(until(now + 5 * 60_000, now), "5m");
        assert_eq!(until(now + 125 * 60_000, now), "2h 5m");
        assert_eq!(until(now + (2 * 1440 + 180) * 60_000, now), "2d 3h");
        assert_eq!(until(now - 60_000, now), "0m");
    }

    #[test]
    fn finds_the_project_by_name_folder_or_as_the_only_one() {
        let list: Vec<Project> = serde_json::from_value(json!([
            project("p1", "demo", "/x/app"),
            project("p2", "other", "/y")
        ]))
        .unwrap();
        assert_eq!(find_project(&list, Some("other"), "/").unwrap().id, "p2");
        assert_eq!(find_project(&list, Some("p1"), "/").unwrap().id, "p1");
        assert_eq!(
            find_project(&list, Some("nope"), "/")
                .unwrap_err()
                .to_string(),
            "no project called nope"
        );
        assert_eq!(find_project(&list, None, "/x/app/src").unwrap().id, "p1");
        assert_eq!(find_project(&list, None, "/y").unwrap().id, "p2");
        assert_eq!(
            find_project(&list, None, "/x/apple")
                .unwrap_err()
                .to_string(),
            "which project? pass -p <name>"
        );
        assert_eq!(
            find_project(&list[..1], None, "/elsewhere").unwrap().id,
            "p1"
        );
    }

    #[test]
    fn splits_file_and_line() {
        assert_eq!(parse_target("src/a.ts:12:3"), ("src/a.ts".into(), Some(12)));
        assert_eq!(parse_target("src/a.ts:12"), ("src/a.ts".into(), Some(12)));
        assert_eq!(parse_target("src/a.ts"), ("src/a.ts".into(), None));
        assert_eq!(parse_target("C:dir"), ("C:dir".into(), None));
    }

    #[test]
    fn prints_wiki_and_test_runs() {
        let w: WikiStatus = serde_json::from_value(wiki_status()).unwrap();
        assert_eq!(
            wiki_lines(&w, 0),
            [
                "wiki       /w · git",
                "remote     none",
                "sync       daily at 03:30",
                "maintainer claude -p {prompt} at 03:00"
            ]
        );
        let w = WikiStatus {
            commits: None,
            exists: false,
            is_git: false,
            sync: saturn_base::protocol::WikiSync {
                at: None,
                last_run: Some(1000),
                last_result: None,
            },
            ..w
        };
        assert_eq!(wiki_lines(&w, 61_000)[0], "wiki       /w (missing)");
        assert_eq!(
            wiki_lines(&w, 61_000)[2],
            "sync       manual · last 1m ago: null"
        );
        assert_eq!(
            wiki_lines(&WikiStatus { path: None, ..w }, 0),
            ["no wiki set up. Run: saturn wiki setup ~/wiki"]
        );
        let r: TestRun = serde_json::from_value(test_run("failed")).unwrap();
        assert_eq!(
            run_lines(&r),
            [
                "✗ unit: 4 passed, 1 failed, 0 skipped in 2.5s",
                "  src/a.ts:3  limits",
                "    boom",
                "  ?  x"
            ]
        );
    }

    #[tokio::test]
    async fn runs_commands_against_saturnd() {
        let fake = daemon().await;
        let tmp = tempfile::tempdir().unwrap();
        let ctx = ctx(&fake, tmp.path());

        let (r, out) = saturn(&ctx, &[]).await;
        assert_eq!((r.unwrap(), out), (0, format!("{HELP}\n")));

        let (r, out) = saturn(&ctx, &["projects"]).await;
        assert_eq!(r.unwrap(), 0);
        assert_eq!(
            out,
            "demo                 p1  /x/app\nother                p2  /y\n"
        );

        let (_, out) = saturn(&ctx, &["ls", "--archived"]).await;
        assert_eq!(
            out,
            "s1  idle    agent   demo@main                    Fix it\ns2  running shell   ?                            zsh\n"
        );
        assert_eq!(
            fake.calls()
                .iter()
                .find(|(m, _)| m == "sessions.list")
                .unwrap()
                .1,
            json!({ "archived": true })
        );

        let (_, out) = saturn(&ctx, &["search", "token", "bucket", "-p", "demo"]).await;
        assert_eq!(
            out,
            "s1  settled  demo@main                    Fix it\n          the \x1b[1mtoken\x1b[0m bucket\n          /w/projects/demo/sessions/a.md\ns2  archived demo@main                    Fix it\n"
        );
        assert_eq!(
            fake.calls()
                .iter()
                .find(|(m, _)| m == "sessions.search")
                .unwrap()
                .1,
            json!({ "query": "token bucket", "projectId": "p1", "limit": 50 })
        );

        let (_, out) = saturn(&ctx, &["settle", "--notes", "done"]).await;
        assert_eq!(out, "settled to /w/a.md (summary is being written)\n");
        assert_eq!(
            fake.calls()
                .iter()
                .find(|(m, _)| m == "sessions.settle")
                .unwrap()
                .1,
            json!({ "id": "s1", "notes": "done" })
        );

        let (_, out) = saturn(&ctx, &["new", "-a", "codex", "fix", "the", "bug"]).await;
        assert_eq!(out, "started New one (s9)\n");
        assert_eq!(
            fake.calls()
                .iter()
                .find(|(m, _)| m == "compose.start")
                .unwrap()
                .1,
            json!({ "projectId": "p1", "agent": "codex", "model": "", "prompt": "fix the bug" })
        );

        let (_, out) = saturn(&ctx, &["shell", "-p", "other", "-b", "feat"]).await;
        assert_eq!(out, "opened shell s8 in /x/app\n");
        assert_eq!(
            fake.calls()
                .iter()
                .find(|(m, _)| m == "sessions.create")
                .unwrap()
                .1,
            json!({ "projectId": "p2", "branch": "feat", "kind": "shell" })
        );

        let (_, out) = saturn(&ctx, &["open", "../README.md:7:2"]).await;
        assert_eq!(out, "opened New one\n");
        assert_eq!(
            fake.calls()
                .iter()
                .find(|(m, _)| m == "editor.open")
                .unwrap()
                .1,
            json!({ "sessionId": "s1", "file": "/x/app/README.md", "line": 7 })
        );

        let (_, out) = saturn(&ctx, &["add", "a", "/b/../c", "-n", "mine"]).await;
        assert_eq!(out, "added mine (p3)\n");
        assert_eq!(
            fake.calls()
                .iter()
                .find(|(m, _)| m == "projects.add")
                .unwrap()
                .1,
            json!({ "name": "mine", "paths": ["/x/app/src/a", "/c"] })
        );

        let (_, out) = saturn(&ctx, &["config", "suggest"]).await;
        assert_eq!(out, "# /x/app/saturn.toml\n[commands]\n");

        let (_, out) = saturn(&ctx, &["wiki"]).await;
        assert!(out.starts_with("wiki       /w · git\n"));
        let (_, out) = saturn(&ctx, &["wiki", "maintain"]).await;
        assert_eq!(out, "started New one\n");
        saturn(&ctx, &["wiki", "setup", "notes", "--sync-at", "04:00"])
            .await
            .0
            .unwrap();
        assert_eq!(
            fake.calls()
                .iter()
                .find(|(m, _)| m == "wiki.setup")
                .unwrap()
                .1,
            json!({ "path": "/x/app/src/notes", "syncAt": "04:00" })
        );

        let (_, out) = saturn(&ctx, &["status"]).await;
        assert_eq!(
            out,
            "saturnd 0.1.0 on box · editor: nvim\nClaude  5h           ███░░░░░░░░░░░░░░░░░  13%\nCodex   not signed in\nbox: cpu 13% · ram 4.0 GB / 16.0 GB · load 0.50 · 2 agents, 5 sessions\nRTX 3090: 41% · 2.0 GB / 24.0 GB · 124 W\npower: 266 W\n"
        );
        let (res, out) = saturn(&ctx, &["usage", "limits"]).await;
        res.unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&out).unwrap()["plans"][0]["windows"][0]["remaining"],
            87.5
        );
        let (res, out) = saturn(&ctx, &["usage", "tokens", "--until", "1970-01-01"]).await;
        res.unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&out).unwrap()["total"]["processed"],
            1050
        );
        saturn(&ctx, &["usage", "--refresh"]).await.0.unwrap();
        assert_eq!(
            fake.calls()
                .iter()
                .rev()
                .find(|(m, _)| m == "usage.get")
                .unwrap()
                .1,
            json!({ "refresh": true })
        );
    }

    #[tokio::test]
    async fn rune_commands_require_an_explicit_session_and_report_failed_edits() {
        let fake = daemon().await;
        let tmp = tempfile::tempdir().unwrap();
        let ctx = ctx(&fake, tmp.path());
        assert!(
            saturn(&ctx, &["rune", "run", "user.retry"])
                .await
                .0
                .is_err()
        );
        let (r, out) = saturn(&ctx, &["rune", "run", "user.retry", "--session", "s2"]).await;
        assert_eq!(r.unwrap(), 0);
        assert_eq!(
            serde_json::from_str::<Value>(&out).unwrap(),
            json!({"message":"s2"})
        );
        let (r, out) = saturn(&ctx, &["rune", "reload"]).await;
        assert_eq!(r.unwrap(), 1);
        assert!(out.contains("bad edit"));
    }

    #[tokio::test]
    async fn runs_a_test_and_exits_with_its_result() {
        let fake = daemon().await;
        let tmp = tempfile::tempdir().unwrap();
        let ctx = ctx(&fake, tmp.path());
        let (r, out) = saturn(&ctx, &["test", "passed"]).await;
        assert_eq!(r.unwrap(), 0);
        assert_eq!(
            out,
            "running passed: pnpm test\n✓ unit: 4 passed, 1 failed, 0 skipped in 2.5s\n  src/a.ts:3  limits\n    boom\n  ?  x\n"
        );
        let (r, out) = saturn(&ctx, &["test"]).await;
        assert_eq!(r.unwrap(), 1);
        assert!(out.starts_with("running unit: pnpm test\n✗ unit"));
    }

    #[tokio::test]
    async fn preview_settle_and_import_without_accidentally_running_them() {
        let fake = daemon().await;
        let tmp = tempfile::tempdir().unwrap();
        let ctx = ctx(&fake, tmp.path());
        let (r, out) = saturn(&ctx, &["settle", "--notes", "preserve", "s9", "--dry-run"]).await;
        assert_eq!(r.unwrap(), 0);
        assert_eq!(out, "would settle to /w/a.md\n");
        let (r, out) = saturn(&ctx, &["import", "t3", "--dry-run", "--from", "../test.db"]).await;
        assert_eq!(r.unwrap(), 0);
        assert!(!out.contains('\u{1b}'));
        assert!(out.contains("would import 1 thread (0 open, 1 settled), 2 already here"));
        for invalid in [
            &["import","t3","--from"][..], &["import","t3","--dryrun"],
            &["settle","--notes","--dry-run"], &["settle","s9","--dryrun"],
        ] {
            assert!(saturn(&ctx,invalid).await.0.is_err());
        }
        let calls = fake.calls();
        let requests: Vec<_> = calls.iter()
            .filter(|(m, _)| matches!(m.as_str(), "sessions.settle" | "import.t3"))
            .map(|(_, p)| p.clone())
            .collect();
        assert_eq!(requests, [
            json!({"id":"s9","notes":"preserve","dryRun":true}),
            json!({"path":"/x/app/test.db","dryRun":true}),
        ]);
    }

    #[tokio::test]
    async fn fails_with_a_message() {
        let fake = daemon().await;
        let tmp = tempfile::tempdir().unwrap();
        let ctx = ctx(&fake, tmp.path());
        let err = |r: (anyhow::Result<i32>, String)| r.0.unwrap_err().to_string();
        assert_eq!(
            err(saturn(&ctx, &["frobnicate"]).await),
            "unknown command frobnicate. Try: saturn help"
        );
        assert_eq!(err(saturn(&ctx, &["new"]).await), "write a prompt");
        assert_eq!(
            err(saturn(&ctx, &["new", "-p", "nope", "x"]).await),
            "no project called nope"
        );
        assert_eq!(err(saturn(&ctx, &["open"]).await), "which file?");
        assert_eq!(
            err(saturn(&ctx, &["config"]).await),
            "usage: saturn config suggest [-p project]"
        );
        assert_eq!(
            err(saturn(&ctx, &["wiki", "nope"]).await),
            "unknown wiki command nope"
        );
        assert_eq!(
            err(saturn(&ctx, &["wiki", "setup"]).await),
            "which folder? e.g. saturn wiki setup ~/wiki"
        );
        let outside = Ctx {
            session: None,
            ..ctx.clone()
        };
        assert_eq!(
            err(saturn(&outside, &["settle"]).await),
            "run this inside a Saturn session (SATURN_SESSION is not set)"
        );
        assert_eq!(
            err(saturn(&outside, &["test"]).await),
            "run this inside a Saturn session (SATURN_SESSION is not set)"
        );
        assert_eq!(
            err(saturn(
                &Ctx {
                    session: Some(String::new()),
                    ..ctx.clone()
                },
                &["open", "a"]
            )
            .await),
            "run this inside a Saturn session (SATURN_SESSION is not set)"
        );
        assert_eq!(
            err(saturn(&outside, &["mcp"]).await),
            "saturn mcp runs inside a session, or with --parent <id>"
        );

        let free = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let down = Ctx {
            url: Some(format!("ws://127.0.0.1:{free}")),
            ..ctx.clone()
        };
        assert_eq!(
            err(saturn(&down, &["projects"]).await),
            format!(
                "saturnd is not running at ws://127.0.0.1:{free}. Start it with: saturn daemon"
            )
        );
        let wrong = Ctx {
            token: Some("nope".into()),
            ..ctx
        };
        assert!(
            err(saturn(&wrong, &["projects"]).await)
                .starts_with("saturnd is not running at ws://127.0.0.1:")
        );
    }

    #[tokio::test]
    async fn prints_the_token_for_remote_clients() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Paths {
            config: tmp.path().join("config"),
            state: tmp.path().join("state"),
            data: tmp.path().join("data"),
        };
        let ctx = Ctx {
            paths: p.clone(),
            url: None,
            token: None,
            session: None,
            cwd: "/".into(),
        };
        assert_eq!(
            saturn(&ctx, &["token"]).await.0.unwrap_err().to_string(),
            "no token yet. Start saturnd once first."
        );
        std::fs::create_dir_all(&p.config).unwrap();
        std::fs::create_dir_all(&p.state).unwrap();
        std::fs::write(
            p.config.join("config.toml"),
            "[daemon]\nhost = \"10.0.0.2\"\nport = 9000\n",
        )
        .unwrap();
        std::fs::write(p.state.join("token"), "abc\n").unwrap();
        let (r, out) = saturn(&ctx, &["token"]).await;
        assert_eq!(
            (r.unwrap(), out.as_str()),
            (0, "url   ws://10.0.0.2:9000\ntoken abc\n")
        );
        std::fs::write(
            p.config.join("config.toml"),
            "[daemon]\nhost = \"0.0.0.0\"\n",
        )
        .unwrap();
        assert_eq!(
            saturn(&ctx, &["token"]).await.1,
            format!(
                "url   ws://{}:7317\ntoken abc\n",
                saturn_base::config::hostname()
            )
        );
        let (r, out) = saturn(&ctx, &["pair", "--url", "ws://thor.tail.ts.net:7317"]).await;
        assert_eq!(r.unwrap(), 0);
        assert!(out.contains("█"), "{out}");
        assert!(
            out.ends_with("saturn://pair?url=ws%3A%2F%2Fthor.tail.ts.net%3A7317&token=abc\n"),
            "{out}"
        );
        std::fs::write(p.config.join("config.toml"), "").unwrap();
        assert!(
            saturn(&ctx, &["pair"])
                .await
                .1
                .contains("only works on this machine")
        );
    }
}
