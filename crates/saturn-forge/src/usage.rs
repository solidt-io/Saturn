//! Plan usage for the agent CLIs that are signed in on this machine, and the machine's own load.

use std::path::Path;
use std::pin::Pin;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow};
use regex::Regex;
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, USER_AGENT};
use saturn_base::agents::codex_env;
use saturn_base::protocol::{Gpu, MachineStats, PlanUsage, Sample, UsageWindow};
use serde_json::{Value, json};

type Windows = Pin<Box<dyn Future<Output = Result<Vec<UsageWindow>>> + Send>>;

struct Probe {
    account: Option<std::sync::Arc<std::sync::OnceLock<String>>>,
    source: String,
    windows: Windows,
}

type Probing = Pin<Box<dyn Future<Output = Result<Option<Probe>>> + Send>>;
type ProbeFn = fn() -> Probing;

struct Provider {
    id: &'static str,
    label: &'static str,
    probe: ProbeFn,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn str_of(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn trimmed(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
}

static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+$").expect("valid regex"));

fn time(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_f64() {
        return (n > 0.0).then_some(n as i64);
    }
    let s = v.as_str().filter(|s| !s.trim().is_empty())?;
    let n = if DIGITS.is_match(s) {
        s.parse::<f64>().ok()? as i64
    } else {
        crate::forge::parse_date(s)?
    };
    (n > 0).then_some(n)
}

fn clamp(n: f64) -> f64 {
    n.clamp(0.0, 100.0)
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

fn homedir() -> String {
    saturn_base::paths::home().to_string_lossy().into_owned()
}

fn home(var: &str, fallback: &str) -> String {
    env(var).unwrap_or_else(|| join(&homedir(), fallback))
}

fn join(a: &str, b: &str) -> String {
    Path::new(a).join(b).to_string_lossy().into_owned()
}

fn tilde(path: &str) -> String {
    let h = homedir();
    match path.strip_prefix(&h) {
        Some(rest) => format!("~{rest}"),
        None => path.to_string(),
    }
}

fn read_text(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn parse(raw: &str) -> Result<Value> {
    Ok(serde_json::from_str(raw)?)
}

async fn secret(attrs: &[&str]) -> Option<String> {
    let mut cmd = tokio::process::Command::new("secret-tool");
    cmd.arg("lookup")
        .args(attrs)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(5), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    trimmed(&String::from_utf8_lossy(&out.stdout))
}

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);

struct Resp {
    status: u16,
    body: Vec<u8>,
}

impl Resp {
    fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

async fn send(url: &str, headers: &[(&str, &str)], body: Option<&Value>) -> Result<Resp> {
    let mut h = HeaderMap::new();
    h.insert(USER_AGENT, HeaderValue::from_static("saturn"));
    if body.is_some() {
        h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    }
    for (k, v) in headers {
        h.insert(
            HeaderName::from_bytes(k.as_bytes())?,
            HeaderValue::from_str(v)?,
        );
    }
    let req = match body {
        Some(b) => CLIENT.post(url).body(serde_json::to_string(b)?),
        None => CLIENT.get(url),
    };
    let res = req.headers(h).send().await?;
    let status = res.status().as_u16();
    Ok(Resp {
        status,
        body: res.bytes().await?.to_vec(),
    })
}

fn json_of(res: &Resp, denied: &str) -> Result<Value> {
    if res.status == 401 || res.status == 403 {
        return Err(anyhow!("{denied}"));
    }
    if !res.ok() {
        return Err(anyhow!("usage request failed (HTTP {})", res.status));
    }
    let v: Value = serde_json::from_slice(&res.body)?;
    Ok(if v.is_object() { v } else { json!({}) })
}

fn expired(cli: &str) -> String {
    format!("login expired: start {cli} once to refresh it")
}

pub fn span_label(secs: f64) -> String {
    if secs >= 28.0 * 86400.0 {
        return "month".into();
    }
    if secs >= 6.0 * 86400.0 {
        return "week".into();
    }
    if secs >= 86400.0 {
        return format!("{}d", (secs / 86400.0).floor());
    }
    format!("{}h", ((secs + 1800.0) / 3600.0).floor())
}

fn push(out: &mut Vec<UsageWindow>, label: String, used: Option<f64>, resets_at: Option<i64>) {
    let Some(used) = used else { return };
    if out.iter().any(|w| w.label == label) {
        return;
    }
    out.push(UsageWindow {
        label,
        used: clamp(used),
        resets_at,
    });
}

pub fn claude_windows(v: &Value) -> Vec<UsageWindow> {
    let keys = [
        ("5h", "five_hour"),
        ("week", "seven_day"),
        ("week opus", "seven_day_opus"),
        ("week sonnet", "seven_day_sonnet"),
    ];
    let mut out = Vec::new();
    for (label, key) in keys {
        let w = &v[key];
        push(
            &mut out,
            label.into(),
            num(&w["utilization"]),
            time(&w["resets_at"]),
        );
    }
    for w in arr(&v["model_scoped"]) {
        if let Some(model) = str_of(&w["display_name"]) {
            push(
                &mut out,
                format!("week {}", model.to_lowercase()),
                num(&w["utilization"]),
                time(&w["resets_at"]),
            );
        }
    }
    for l in arr(&v["limits"]) {
        let Some(model) = str_of(&l["scope"]["model"]["display_name"]) else {
            continue;
        };
        if l["kind"].as_str() != Some("weekly_scoped") {
            continue;
        }
        push(
            &mut out,
            format!("week {}", model.to_lowercase()),
            num(&l["percent"]),
            time(&l["resets_at"]),
        );
    }
    out
}

pub fn codex_windows(v: &Value) -> Vec<UsageWindow> {
    let rl = &v["rate_limit"];
    let mut out = Vec::new();
    for key in ["primary_window", "secondary_window"] {
        let w = &rl[key];
        let Some(secs) = num(&w["limit_window_seconds"]) else {
            continue;
        };
        let reset = num(&w["reset_at"]).map(|r| (r * 1000.0) as i64);
        push(&mut out, span_label(secs), num(&w["used_percent"]), reset);
    }
    out
}

fn agy_span(window: &str) -> Option<&'static str> {
    match window {
        "5h" => Some("5h"),
        "weekly" => Some("week"),
        _ => None,
    }
}

fn agy_family(id: &str, group: Option<String>) -> String {
    if id.starts_with("gemini-argon-") {
        return group.unwrap_or_else(|| "Gemini Argon".into());
    }
    if id.starts_with("gemini-carbon-") {
        return group.unwrap_or_else(|| "Gemini Carbon".into());
    }
    if id.starts_with("gemini-") {
        return "Gemini".into();
    }
    if id.starts_with("3p-") {
        return "Claude & GPT".into();
    }
    group.unwrap_or_else(|| id.to_string())
}

/// Reads `command.data` from `agy -p /usage --output-format json`.
pub fn antigravity_windows(v: &Value) -> Vec<UsageWindow> {
    let mut out = Vec::new();
    for g in arr(&v["groups"]) {
        for b in arr(&g["buckets"]) {
            let (Some(id), Some(left)) = (str_of(&b["id"]), num(&b["remaining_fraction"])) else {
                continue;
            };
            if b["disabled"] == Value::Bool(true) {
                continue;
            }
            let kind = agy_span(&str_of(&b["window"]).unwrap_or_default())
                .map(str::to_string)
                .or_else(|| str_of(&b["name"]))
                .unwrap_or_else(|| "quota".into());
            push(
                &mut out,
                format!("{kind} {}", agy_family(&id, str_of(&g["name"]))),
                Some((1.0 - left.clamp(0.0, 1.0)) * 100.0),
                time(&b["reset_time"]),
            );
        }
    }
    out
}

/// The first JSON line agy prints in print mode; without a login it prints an error and then waits for one.
pub fn agy_usage(line: &str) -> Result<Vec<UsageWindow>> {
    let v = parse(line)?;
    if v["status"].as_str() != Some("SUCCESS") {
        let err = str_of(&v["error"]).unwrap_or_else(|| "agy /usage failed".into());
        return Err(if err.contains("authentication") {
            anyhow!("not signed in: start agy once to sign in")
        } else {
            anyhow!(err)
        });
    }
    Ok(antigravity_windows(&v["command"]["data"]))
}

const GROK_KEYS: [&str; 2] = [
    "https://auth.x.ai::b1a00492-073a-47ea-816f-4c329264a828",
    "https://accounts.x.ai/sign-in",
];

pub fn grok_token(v: &Value) -> Option<String> {
    for k in GROK_KEYS {
        let c = &v[k];
        if c.as_object().is_none_or(|m| m.is_empty()) {
            continue;
        }
        return if c["auth_mode"].as_str() == Some("api_key") {
            None
        } else {
            str_of(&c["key"])
        };
    }
    None
}

pub fn grok_windows(v: &Value) -> Vec<UsageWindow> {
    let c = &v["config"];
    let period = &c["currentPeriod"];
    let kind = str_of(&period["type"]).unwrap_or_default();
    let kind = kind.strip_prefix("USAGE_PERIOD_TYPE_").unwrap_or(&kind);
    let label = match kind {
        "WEEKLY" => "week",
        "MONTHLY" => "month",
        _ => "credits",
    };
    let (start, end) = (time(&period["start"]), time(&period["end"]));
    let mut used = num(&c["creditUsagePercent"]);
    // A fresh period omits the percentage instead of sending 0.
    if let (None, Some(s), Some(e)) = (used, start, end)
        && label != "credits"
        && s < e
    {
        used = Some(0.0);
    }
    let mut out = Vec::new();
    push(&mut out, label.into(), used, end);
    out
}

const CURSOR_KEYS: [(&str, &str); 3] = [
    ("totalPercentUsed", "month"),
    ("autoPercentUsed", "month cursor models"),
    ("apiPercentUsed", "month other models"),
];

pub fn cursor_windows(v: &Value) -> Vec<UsageWindow> {
    let plan = &v["planUsage"];
    let mut out = Vec::new();
    for (key, label) in CURSOR_KEYS {
        push(
            &mut out,
            label.into(),
            num(&plan[key]),
            time(&v["billingCycleEnd"]),
        );
    }
    out
}

pub fn opencode_windows(v: &Value) -> Vec<UsageWindow> {
    let u = &v["usage"];
    let mut out = Vec::new();
    for (key, label) in [("rolling", "5h"), ("weekly", "week"), ("monthly", "month")] {
        let w = &u[key];
        push(
            &mut out,
            label.into(),
            num(&w["percent"]),
            time(&w["resetsAt"]),
        );
    }
    out
}

pub fn mistral_windows(v: &Value) -> Vec<UsageWindow> {
    let mut out = Vec::new();
    for (key, label) in [("vibe_budget", "month"), ("api_budget", "month API")] {
        let b = &v[key];
        push(
            &mut out,
            label.into(),
            num(&b["usage_percentage"]),
            time(&b["reset_at"]),
        );
    }
    out
}

static ENV_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:export\s+)?([A-Za-z0-9_]+)\s*=\s*(.*?)\s*$").expect("valid regex")
});

pub fn env_value(raw: &str, key: &str) -> Option<String> {
    for line in raw.split('\n') {
        let Some(m) = ENV_LINE.captures(line) else {
            continue;
        };
        if &m[1] != key {
            continue;
        }
        let v = &m[2];
        let q = v.chars().next();
        let unquoted = match q {
            Some(c @ ('\'' | '"')) if v.len() >= 2 && v.ends_with(c) => &v[1..v.len() - 1],
            _ => v,
        };
        return trimmed(unquoted);
    }
    None
}

fn probe<F>(f: F) -> Probing
where
    F: Future<Output = Result<Option<Probe>>> + Send + 'static,
{
    Box::pin(f)
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

/// Ask each CLI for account metadata only. The CLI owns its authentication.
/// Never log raw replies, which can include account identifiers.
fn account_key(provider: &str, workspace: &str, subscriber: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    if workspace.trim().is_empty() || subscriber.trim().is_empty() {
        return None;
    }
    let identity = (
        provider,
        workspace.trim(),
        subscriber.trim().to_ascii_lowercase(),
    );
    Some(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&identity).ok()?)
    ))
}

// Never forward raw account details or use quota readings as identifiers.
fn local_identity(profile: Option<&str>, cli: &str, email: Option<&str>) -> Option<String> {
    match cli {
        "codex" => {
            let path = join(
                &profile
                    .map(str::to_owned)
                    .unwrap_or_else(|| home("CODEX_HOME", ".codex")),
                "auth.json",
            );
            let auth = parse(&read_text(&path)?).ok()?;
            account_key(cli, auth.pointer("/tokens/account_id")?.as_str()?, email?)
        }
        "claude"
            if env("ANTHROPIC_API_KEY").is_none() && env("CLAUDE_CODE_OAUTH_TOKEN").is_none() =>
        {
            let path = join(&home("CLAUDE_CONFIG_DIR", ""), ".claude.json");
            let config = parse(&read_text(&path)?).ok()?;
            let profile = &config["oauthAccount"];
            account_key(
                cli,
                profile["organizationUuid"].as_str()?,
                profile["accountUuid"].as_str()?,
            )
        }
        _ => None,
    }
}

#[test]
fn identifies_subscribers_without_exposing_email() {
    let a = account_key("codex", "org", "A@example.com");
    assert_eq!(a, account_key("codex", "org", "a@example.com"));
    assert_ne!(a, account_key("codex", "org", "b@example.com"));
    assert_ne!(a, account_key("codex", "other", "a@example.com"));
    assert_eq!(account_key("codex", "", "a@example.com"), None);
    assert!(!a.unwrap().contains("@"));
}

async fn cli_limits(
    home: Option<String>,
    cli: &'static str,
    account: std::sync::Arc<std::sync::OnceLock<String>>,
) -> Result<Vec<UsageWindow>> {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let temp = tempfile::tempdir()?;
    let mut cmd = tokio::process::Command::new(cli);
    if cli == "claude" {
        cmd.args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
            "--strict-mcp-config",
            "--tools",
            "",
            "--settings",
            r#"{"disableAllHooks":true}"#,
            "--setting-sources",
            "user",
        ]);
    } else {
        cmd.arg("app-server");
    }
    let mut child = cmd
        .envs(home.as_deref().map(codex_env).unwrap_or_default())
        .current_dir(temp.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    if cli == "claude" {
        input.write_all(b"{\"type\":\"control_request\",\"request_id\":\"limits\",\"request\":{\"subtype\":\"get_usage\",\"skip_behaviors\":true}}\n").await?;
        input.shutdown().await?;
    } else {
        input.write_all(b"{\"method\":\"initialize\",\"id\":1,\"params\":{\"clientInfo\":{\"name\":\"saturn\",\"version\":\"0.1.0\"}}}\n").await?;
    }
    // Codex can answer the two independent requests in either order.
    let mut pending = None;
    let mut identity_received = false;
    loop {
        let line = if let Some((deadline, _)) = &pending {
            match tokio::time::timeout_at(*deadline, lines.next_line()).await {
                Ok(line) => line?,
                Err(_) => None,
            }
        } else {
            lines.next_line().await?
        };
        let Some(line) = line else { break };
        let Ok(m) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if cli == "codex" && m["id"] == 1 && m["result"].is_object() {
            input.write_all(b"{\"method\":\"initialized\"}\n{\"method\":\"account/read\",\"id\":3,\"params\":{\"refreshToken\":false}}\n{\"method\":\"account/rateLimits/read\",\"id\":2}\n").await?;
            continue;
        }
        if cli == "codex" && m["id"] == 3 {
            if let Some(key) = local_identity(
                home.as_deref(),
                cli,
                m.pointer("/result/account/email").and_then(Value::as_str),
            ) {
                let _ = account.set(key);
            }
            identity_received = true;
            if pending.is_some() {
                break;
            }
            continue;
        }
        let windows = if cli == "claude" && m["response"]["request_id"] == "limits" {
            if let Some(key) = local_identity(None, cli, None) {
                let _ = account.set(key);
            }
            claude_windows(&m["response"]["response"]["rate_limits"])
        } else if cli == "codex" && m["id"] == 2 {
            let windows = codex_app_windows(&m["result"]);
            if !identity_received && !windows.is_empty() {
                pending = Some((
                    tokio::time::Instant::now() + Duration::from_secs(2),
                    windows,
                ));
                continue;
            }
            windows
        } else {
            continue;
        };
        drop(input);
        if tokio::time::timeout(Duration::from_millis(300), child.wait())
            .await
            .is_err()
        {
            let _ = child.kill().await;
        }
        if !windows.is_empty() {
            return Ok(windows);
        }
        break;
    }
    if let Some((_, windows)) = pending {
        return Ok(windows);
    }
    Err(anyhow!(
        "{cli} did not report plan limits. Check your login in the CLI."
    ))
}

pub fn codex_app_windows(v: &Value) -> Vec<UsageWindow> {
    let limits = v
        .pointer("/rateLimitsByLimitId/codex")
        .filter(|l| l.is_object())
        .unwrap_or(&v["rateLimits"]);
    let mut out = Vec::new();
    for key in ["primary", "secondary"] {
        let w = &limits[key];
        let Some(minutes) = num(&w["windowDurationMins"]) else {
            continue;
        };
        push(
            &mut out,
            span_label(minutes * 60.0),
            num(&w["usedPercent"]),
            num(&w["resetsAt"]).map(|t| (t * 1000.0) as i64),
        );
    }
    out
}

/// Stream events use fractions, while get_usage already returns percentages.
pub fn claude_live_windows(info: &Value) -> Vec<UsageWindow> {
    let mut out = Vec::new();
    for (key, label) in [
        ("five_hour", "5h"),
        ("seven_day", "week"),
        ("seven_day_opus", "week opus"),
        ("seven_day_sonnet", "week sonnet"),
    ] {
        let nested = &info["unifiedWindows"][key];
        let w = if nested["utilization"].is_number() {
            nested
        } else if info["rateLimitType"] == key {
            info
        } else {
            continue;
        };
        push(
            &mut out,
            label.into(),
            num(&w["utilization"]).map(|x| x * 100.0),
            num(&w["resetsAt"]).map(|t| (t * 1000.0) as i64),
        );
    }
    out
}

async fn cli_probe(cli: &'static str, home: Option<String>) -> Result<Option<Probe>> {
    if !saturn_base::agents::on_path(cli, None) {
        return Ok(None);
    }
    let account = std::sync::Arc::new(std::sync::OnceLock::new());
    Ok(Some(Probe {
        account: Some(account.clone()),
        source: if cli == "claude" {
            "Claude Code"
        } else {
            "Codex app-server"
        }
        .into(),
        windows: Box::pin(cli_limits(home, cli, account)),
    }))
}

// Google allows only its own client on an Antigravity login, so ask agy itself; /usage spends no tokens.
async fn antigravity() -> Result<Option<Probe>> {
    if !saturn_base::agents::on_path("agy", None) {
        return Ok(None);
    }
    let windows = Box::pin(async move {
        use tokio::io::AsyncBufReadExt;
        let mut child = tokio::process::Command::new("agy")
            .args(["-p", "/usage", "--output-format", "json"])
            .current_dir(std::env::temp_dir())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .env("BROWSER", "true")
            .kill_on_drop(true)
            .spawn()?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("agy gave no output"))?;
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        let line = tokio::time::timeout(Duration::from_secs(30), lines.next_line())
            .await
            .map_err(|_| anyhow!("agy /usage timed out"))??
            .ok_or_else(|| anyhow!("agy /usage printed nothing"))?;
        let _ = child.kill().await;
        agy_usage(&line)
    });
    Ok(Some(Probe {
        account: None,
        source: "agy /usage".into(),
        windows,
    }))
}

async fn grok() -> Result<Option<Probe>> {
    if env("XAI_API_KEY").is_some() {
        return Ok(None);
    }
    let file = join(&home("GROK_HOME", ".grok"), "auth.json");
    let from_env = env("GROK_AUTH");
    let Some(raw) = from_env
        .clone()
        .or_else(|| read_text(&file))
        .filter(|r| !r.is_empty())
    else {
        return Ok(None);
    };
    let Some(token) = grok_token(&parse(&raw)?) else {
        return Ok(None);
    };
    let windows = Box::pin(async move {
        let auth = bearer(&token);
        let res = send(
            "https://cli-chat-proxy.grok.com/v1/billing?format=credits",
            &[("Authorization", auth.as_str())],
            None,
        )
        .await?;
        if res.status == 403 && String::from_utf8_lossy(&res.body).contains("WKE=privacy-mode:") {
            return Err(anyhow!(
                "switch your xAI account to Privacy Mode to show Grok usage"
            ));
        }
        Ok(grok_windows(&json_of(&res, &expired("grok"))?))
    });
    let source = if from_env.is_some() {
        "GROK_AUTH".into()
    } else {
        tilde(&file)
    };
    Ok(Some(Probe {
        account: None,
        source,
        windows,
    }))
}

const CURSOR_API: &str = "https://api2.cursor.sh";

async fn cursor() -> Result<Option<Probe>> {
    let token = std::env::var("CURSOR_AUTH_TOKEN")
        .ok()
        .and_then(|v| trimmed(&v));
    let key = std::env::var("CURSOR_API_KEY")
        .ok()
        .and_then(|v| trimmed(&v));
    if token.is_none() && key.is_none() {
        return Ok(None);
    }
    let endpoint = std::env::var("CURSOR_API_ENDPOINT")
        .ok()
        .and_then(|v| trimmed(&v))
        .unwrap_or_else(|| CURSOR_API.into());
    let endpoint = endpoint.strip_suffix('/').unwrap_or(&endpoint).to_string();
    let source = if token.is_some() {
        "CURSOR_AUTH_TOKEN"
    } else {
        "CURSOR_API_KEY"
    };
    let windows = Box::pin(async move {
        let access = match token {
            Some(t) => t,
            None => {
                if endpoint != CURSOR_API {
                    return Err(anyhow!(
                        "Cursor usage with an API key needs the default Cursor endpoint"
                    ));
                }
                let auth = bearer(key.as_deref().unwrap_or_default());
                let res = send(
                    &format!("{CURSOR_API}/auth/exchange_user_api_key"),
                    &[("Authorization", auth.as_str())],
                    Some(&json!({})),
                )
                .await?;
                let ex = json_of(&res, "CURSOR_API_KEY was rejected")?;
                str_of(&ex["accessToken"]).ok_or_else(|| {
                    anyhow!("Cursor did not return an access token for CURSOR_API_KEY")
                })?
            }
        };
        let auth = bearer(&access);
        let headers = [
            ("Authorization", auth.as_str()),
            ("connect-protocol-version", "1"),
            ("x-cursor-client-type", "cli"),
        ];
        let res = send(
            &format!("{endpoint}/aiserver.v1.DashboardService/GetCurrentPeriodUsage"),
            &headers,
            Some(&json!({})),
        )
        .await?;
        Ok(cursor_windows(&json_of(&res, &expired("cursor-agent"))?))
    });
    Ok(Some(Probe {
        account: None,
        source: source.into(),
        windows,
    }))
}

async fn opencode() -> Result<Option<Probe>> {
    let data = env("XDG_DATA_HOME").unwrap_or_else(|| join(&homedir(), ".local/share"));
    let file = Path::new(&data)
        .join("opencode")
        .join("auth.json")
        .to_string_lossy()
        .into_owned();
    let raw = read_text(&file).filter(|r| !r.is_empty());
    let go = match raw {
        Some(r) => parse(&r)?["opencode-go"].clone(),
        None => Value::Null,
    };
    let from_file = if go["type"].as_str() == Some("api") {
        str_of(&go["key"])
    } else {
        None
    };
    let Some(key) = from_file.clone().or_else(|| {
        std::env::var("OPENCODE_API_KEY")
            .ok()
            .and_then(|v| trimmed(&v))
    }) else {
        return Ok(None);
    };
    let windows = Box::pin(async move {
        let auth = bearer(&key);
        let res = send(
            "https://opencode.ai/zen/go/v1/usage",
            &[("Authorization", auth.as_str())],
            None,
        )
        .await?;
        Ok(opencode_windows(&json_of(
            &res,
            "OpenCode Go rejected the key: run opencode auth login",
        )?))
    });
    let source = if from_file.is_some() {
        tilde(&file)
    } else {
        "OPENCODE_API_KEY".into()
    };
    Ok(Some(Probe {
        account: None,
        source,
        windows,
    }))
}

async fn vibe_key() -> Option<(String, String)> {
    if let Some(k) = std::env::var("MISTRAL_API_KEY")
        .ok()
        .and_then(|v| trimmed(&v))
    {
        return Some((k, "MISTRAL_API_KEY".into()));
    }
    let file = join(&home("VIBE_HOME", ".vibe"), ".env");
    if let Some(k) = env_value(&read_text(&file).unwrap_or_default(), "MISTRAL_API_KEY") {
        return Some((k, tilde(&file)));
    }
    // vibe --setup stores the key with Python keyring.
    let stored = secret(&["service", "ai.mistral.vibe", "username", "MISTRAL_API_KEY"]).await?;
    Some((stored, "keyring ai.mistral.vibe".into()))
}

async fn vibe() -> Result<Option<Probe>> {
    let Some((key, source)) = vibe_key().await else {
        return Ok(None);
    };
    let windows = Box::pin(async move {
        let auth = bearer(&key);
        let res = send(
            "https://api.mistral.ai/v1/billing/budget",
            &[("Authorization", auth.as_str())],
            None,
        )
        .await?;
        if res.status == 403 {
            return Err(anyhow!(
                "this Mistral key may not read usage (needs see_org_inference_usage)"
            ));
        }
        Ok(mistral_windows(&json_of(
            &res,
            "Mistral rejected the API key: run vibe --setup",
        )?))
    });
    Ok(Some(Probe {
        account: None,
        source,
        windows,
    }))
}

const PROVIDERS: [Provider; 7] = [
    Provider {
        id: "claude",
        label: "Claude",
        probe: || probe(cli_probe("claude", None)),
    },
    Provider {
        id: "codex",
        label: "Codex",
        probe: || probe(cli_probe("codex", None)),
    },
    Provider {
        id: "antigravity",
        label: "Antigravity",
        probe: || probe(antigravity()),
    },
    Provider {
        id: "vibe",
        label: "Mistral Vibe",
        probe: || probe(vibe()),
    },
    Provider {
        id: "cursor",
        label: "Cursor",
        probe: || probe(cursor()),
    },
    Provider {
        id: "grok",
        label: "Grok",
        probe: || probe(grok()),
    },
    Provider {
        id: "opencode",
        label: "OpenCode Go",
        probe: || probe(opencode()),
    },
];

async fn plan(id: &str, label: &str, probe: Probing) -> Option<PlanUsage> {
    let base = |source: String, windows: Vec<UsageWindow>, error: Option<String>| PlanUsage {
        provider_snapshot: false,
        overage_enabled: None,
        account_key: None,
        provider: id.into(),
        label: label.into(),
        source,
        windows,
        error,
        fetched_at: now(),
    };
    let probe = match probe.await {
        Ok(Some(probe)) => probe,
        Ok(None) => return None,
        Err(e) => {
            return Some(base(
                String::new(),
                Vec::new(),
                Some(format!("unreadable credentials: {e}")),
            ));
        }
    };
    Some(
        match tokio::time::timeout(Duration::from_secs(10), probe.windows).await {
            Ok(Ok(windows)) => PlanUsage {
                account_key: probe.account.and_then(|key| key.get().cloned()),
                ..base(probe.source, windows, None)
            },
            Ok(Err(e)) => base(probe.source, Vec::new(), Some(e.to_string())),
            Err(_) => base(
                probe.source,
                Vec::new(),
                Some("usage request timed out".into()),
            ),
        },
    )
}

/// Every signed-in provider, plus the Codex agents with a home of their own, given as name and home.
pub async fn plans(codex_homes: &[(String, String)]) -> Vec<PlanUsage> {
    let mut all = Vec::new();
    for p in &PROVIDERS {
        let own = codex_homes.iter().any(|(name, _)| name == p.id);
        if !own {
            all.push(plan(p.id, p.label, (p.probe)()));
        }
        if p.id == "codex" {
            all.extend(codex_homes.iter().map(|(name, home)| {
                let label = if name == p.id { p.label } else { name };
                plan(name, label, probe(cli_probe("codex", Some(home.clone()))))
            }));
        }
    }
    futures_util::future::join_all(all)
        .await
        .into_iter()
        .flatten()
        .collect()
}

#[derive(Clone, Copy)]
struct CpuTimes {
    idle: u64,
    total: u64,
}

// The first call measures since boot, where the daemon measured since it loaded this module.
static LAST_CPU: Mutex<CpuTimes> = Mutex::new(CpuTimes { idle: 0, total: 0 });

/// os.cpus() totals: user + nice + sys + idle + irq, summed over every core.
fn cpu_times() -> CpuTimes {
    let stat = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    let Some(line) = stat.lines().find(|l| l.starts_with("cpu ")) else {
        return CpuTimes { idle: 0, total: 0 };
    };
    let f: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .map(|x| x.parse().unwrap_or(0))
        .collect();
    let at = |i: usize| f.get(i).copied().unwrap_or(0);
    CpuTimes {
        idle: at(3),
        total: at(0) + at(1) + at(2) + at(3) + at(5),
    }
}

fn meminfo(key: &str) -> Option<u64> {
    let m = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = m
        .lines()
        .find(|l| l.starts_with(key) && l[key.len()..].starts_with(':'))?;
    let kb: u64 = line[key.len() + 1..]
        .trim()
        .strip_suffix("kB")?
        .trim()
        .parse()
        .ok()?;
    Some(kb * 1024)
}

fn sysconf(name: libc::c_int) -> u64 {
    // SAFETY: sysconf only reads a system constant.
    let v = unsafe { libc::sysconf(name) };
    v.max(0) as u64
}

fn totalmem() -> u64 {
    meminfo("MemTotal")
        .unwrap_or_else(|| sysconf(libc::_SC_PHYS_PAGES) * sysconf(libc::_SC_PAGESIZE))
}

fn mem_available(total: u64) -> u64 {
    meminfo("MemAvailable")
        .or_else(|| meminfo("MemFree"))
        .unwrap_or(total)
}

fn loadavg() -> [f64; 3] {
    let mut l = [0f64; 3];
    // SAFETY: getloadavg writes at most the 3 elements it is given.
    let n = unsafe { libc::getloadavg(l.as_mut_ptr(), 3) };
    if n < 0 { [0.0; 3] } else { l }
}

fn uptime() -> f64 {
    let s = std::fs::read_to_string("/proc/uptime").unwrap_or_default();
    s.split_whitespace()
        .next()
        .and_then(|x| x.parse().ok())
        .unwrap_or(0.0)
}

fn platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

pub fn worker_resources() -> (Option<f64>, Option<u64>) {
    // Separate sampling window keeps scheduler traffic from perturbing Usage.
    static PREV: Mutex<Option<(CpuTimes, std::time::Instant, Option<f64>)>> = Mutex::new(None);
    let mut previous = PREV.lock().unwrap_or_else(|e| e.into_inner());
    let current = cpu_times();
    let cpu = match *previous {
        Some((_, at, value)) if at.elapsed() < std::time::Duration::from_secs(1) => value,
        last => {
            let percent = last.and_then(|(old, _, _)| {
                let elapsed = current.total.checked_sub(old.total)?;
                let idle = current.idle.checked_sub(old.idle)?;
                (elapsed > 0 && idle <= elapsed)
                    .then(|| 100.0 * (elapsed - idle) as f64 / elapsed as f64)
            });
            *previous = Some((current, std::time::Instant::now(), percent));
            percent
        }
    };
    (
        cpu,
        meminfo("MemAvailable")
            .or_else(|| meminfo("MemFree"))
            .map(|bytes| bytes / 1048576),
    )
}

pub fn machine(name: &str, agents: u32, sessions: u32) -> MachineStats {
    let now = cpu_times();
    let cpu = {
        let mut last = LAST_CPU.lock().unwrap_or_else(|e| e.into_inner());
        let dt = now.total.saturating_sub(last.total);
        let cpu = if dt > 0 {
            1.0 - now.idle.saturating_sub(last.idle) as f64 / dt as f64
        } else {
            0.0
        };
        *last = now;
        cpu
    };
    let total = totalmem();
    MachineStats {
        pressure: Default::default(),
        name: name.into(),
        platform: platform().into(),
        cpu: (cpu * 1000.0).round() / 10.0,
        mem_used: total.saturating_sub(mem_available(total)),
        mem_total: total,
        load: loadavg(),
        agents,
        sessions,
        uptime: uptime(),
        gpus: LATEST.lock().map(|l| l.0.clone()).unwrap_or_default(),
        power: LATEST.lock().ok().and_then(|l| l.1),
    }
}

/// The GPUs and power from the last sample, so that machine() does not start nvidia-smi on every call.
static LATEST: Mutex<(Vec<Gpu>, Option<f64>)> = Mutex::new((Vec::new(), None));

/// Takes the readings the daemon keeps as history. CPU is measured since the previous sample.
pub struct Sampler {
    cpu: CpuTimes,
}

impl Default for Sampler {
    fn default() -> Self {
        Self { cpu: cpu_times() }
    }
}

impl Sampler {
    pub async fn sample(&mut self) -> Sample {
        let now_cpu = cpu_times();
        let dt = now_cpu.total.saturating_sub(self.cpu.total);
        let cpu = if dt > 0 {
            1.0 - now_cpu.idle.saturating_sub(self.cpu.idle) as f64 / dt as f64
        } else {
            0.0
        };
        self.cpu = now_cpu;
        let gpus = gpus().await;
        let power = power();
        if let Ok(mut l) = LATEST.lock() {
            *l = (gpus.clone(), power);
        }
        let total = totalmem();
        let some = !gpus.is_empty();
        let watts: Vec<f64> = gpus.iter().filter_map(|g| g.power).collect();
        Sample {
            at: now(),
            cpu: (cpu * 1000.0).round() / 10.0,
            mem_used: total.saturating_sub(mem_available(total)),
            mem_total: total,
            gpu: some.then(|| gpus.iter().map(|g| g.util).sum::<f64>() / gpus.len() as f64),
            gpu_mem: some.then(|| gpus.iter().map(|g| g.mem_used).sum()),
            gpu_mem_total: some.then(|| gpus.iter().map(|g| g.mem_total).sum()),
            power,
            gpu_power: (!watts.is_empty()).then(|| watts.iter().sum()),
        }
    }
}

async fn gpus() -> Vec<Gpu> {
    let mut all = nvidia().await;
    all.extend(amd());
    all
}

/// One line per card: name, utilization %, memory used and total in MiB, power in W.
fn parse_nvidia(out: &str) -> Vec<Gpu> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').map(str::trim).collect();
            let n = |i: usize| f.get(i).and_then(|x| x.parse::<f64>().ok());
            Some(Gpu {
                name: f.first().filter(|n| !n.is_empty())?.to_string(),
                util: n(1)?,
                mem_used: (n(2)? * 1_048_576.0) as u64,
                mem_total: (n(3)? * 1_048_576.0) as u64,
                power: n(4),
            })
        })
        .collect()
}

async fn nvidia() -> Vec<Gpu> {
    let mut cmd = tokio::process::Command::new("nvidia-smi");
    cmd.args([
        "--query-gpu=name,utilization.gpu,memory.used,memory.total,power.draw",
        "--format=csv,noheader,nounits",
    ])
    .stdin(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(5), cmd.output()).await {
        Ok(Ok(o)) if o.status.success() => parse_nvidia(&String::from_utf8_lossy(&o.stdout)),
        _ => Vec::new(),
    }
}

fn read_num(path: &Path) -> Option<f64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// AMD cards report through sysfs; power is the hwmon average in microwatts.
fn amd() -> Vec<Gpu> {
    let Ok(cards) = std::fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    cards
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.starts_with("card") && !n.contains('-')
        })
        .filter_map(|e| {
            let dev = e.path().join("device");
            let util = read_num(&dev.join("gpu_busy_percent"))?;
            let power = std::fs::read_dir(dev.join("hwmon"))
                .ok()
                .and_then(|mut d| d.next())
                .and_then(|h| h.ok())
                .and_then(|h| {
                    read_num(&h.path().join("power1_average"))
                        .or_else(|| read_num(&h.path().join("power1_input")))
                })
                .map(|uw| uw / 1e6);
            Some(Gpu {
                name: "AMD GPU".into(),
                util,
                mem_used: read_num(&dev.join("mem_info_vram_used")).unwrap_or(0.0) as u64,
                mem_total: read_num(&dev.join("mem_info_vram_total")).unwrap_or(0.0) as u64,
                power,
            })
        })
        .collect()
}

/// What the machine draws: a power supply that reports its total (Corsair and similar), else the battery while it discharges.
fn power() -> Option<f64> {
    psu(Path::new("/sys/class/hwmon")).or_else(|| battery(Path::new("/sys/class/power_supply")))
}

fn psu(root: &Path) -> Option<f64> {
    for h in std::fs::read_dir(root).ok()?.flatten() {
        for i in 1..=8 {
            let label = std::fs::read_to_string(h.path().join(format!("power{i}_label")));
            if label.is_ok_and(|l| l.trim().eq_ignore_ascii_case("power total")) {
                return read_num(&h.path().join(format!("power{i}_input"))).map(|uw| uw / 1e6);
            }
        }
    }
    None
}

fn battery(root: &Path) -> Option<f64> {
    let mut sum = None;
    for b in std::fs::read_dir(root).ok()?.flatten() {
        let p = b.path();
        let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        let status = std::fs::read_to_string(p.join("status")).unwrap_or_default();
        if kind.trim() != "Battery" || status.trim() != "Discharging" {
            continue;
        }
        let w = read_num(&p.join("power_now"))
            .map(|uw| uw / 1e6)
            .or_else(|| {
                Some(read_num(&p.join("current_now"))? * read_num(&p.join("voltage_now"))? / 1e12)
            });
        if let Some(w) = w {
            sum = Some(sum.unwrap_or(0.0) + w);
        }
    }
    sum
}

#[cfg(test)]
mod sensor_tests {
    use super::*;

    #[test]
    fn nvidia_lines_become_gpus() {
        let g = parse_nvidia(
            "NVIDIA GeForce RTX 3090, 10, 2116, 24576, 124.08\nNVIDIA GeForce RTX 3090, 0, 2, 24576, [N/A]\n",
        );
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].util, 10.0);
        assert_eq!(g[0].mem_total, 24576 * 1_048_576);
        assert_eq!(g[0].power, Some(124.08));
        assert_eq!(g[1].power, None);
    }

    #[test]
    fn power_comes_from_the_psu_total_or_a_discharging_battery() {
        let d = tempfile::tempdir().unwrap();
        let h = d.path().join("hwmon/hwmon9");
        std::fs::create_dir_all(&h).unwrap();
        std::fs::write(h.join("power1_label"), "power +12v\n").unwrap();
        std::fs::write(h.join("power1_input"), "218000000\n").unwrap();
        std::fs::write(h.join("power2_label"), "power total\n").unwrap();
        std::fs::write(h.join("power2_input"), "266000000\n").unwrap();
        assert_eq!(psu(&d.path().join("hwmon")), Some(266.0));

        let b = d.path().join("ps/BAT0");
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(b.join("type"), "Battery\n").unwrap();
        std::fs::write(b.join("status"), "Charging\n").unwrap();
        std::fs::write(b.join("power_now"), "9500000\n").unwrap();
        assert_eq!(battery(&d.path().join("ps")), None);
        std::fs::write(b.join("status"), "Discharging\n").unwrap();
        assert_eq!(battery(&d.path().join("ps")), Some(9.5));
    }
}

#[tokio::test]
#[ignore = "queries the locally signed-in CLIs without sending a prompt"]
async fn installed_cli_limits() {
    for id in ["codex", "claude"] {
        let windows = tokio::time::timeout(
            Duration::from_secs(10),
            cli_limits(None, id, Default::default()),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(!windows.is_empty());
        println!(
            "{id}: {:?}",
            windows.iter().map(|w| &w.label).collect::<Vec<_>>()
        );
    }
}
