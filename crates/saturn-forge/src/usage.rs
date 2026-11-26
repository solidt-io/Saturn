//! Plan usage for the agent CLIs that are signed in on this machine, and the machine's own load.

use std::path::Path;
use std::pin::Pin;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow};
use base64::Engine;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use regex::Regex;
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, USER_AGENT};
use saturn_base::protocol::{Gpu, MachineStats, PlanUsage, Sample, UsageWindow};
use serde_json::{Value, json};

const HOUR: i64 = 3_600_000;
const WEEK: i64 = 7 * 24 * HOUR;

type Windows = Pin<Box<dyn Future<Output = Result<Vec<UsageWindow>>> + Send>>;

struct Probe {
    source: String,
    windows: Windows,
}

type ProbeFn = fn() -> Pin<Box<dyn Future<Output = Result<Option<Probe>>> + Send>>;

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

fn agy_span(window: &str) -> Option<(&'static str, i64)> {
    match window {
        "5h" => Some(("5h", 5 * HOUR)),
        "weekly" => Some(("week", WEEK)),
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

pub fn antigravity_windows(v: &Value, requested_at: i64) -> Vec<UsageWindow> {
    let groups = arr(&v["groups"]);
    let flat = [json!({ "buckets": v["buckets"] })];
    let list: &[Value] = if groups.iter().any(|g| !arr(&g["buckets"]).is_empty()) {
        groups
    } else {
        &flat
    };
    let mut out = Vec::new();
    for g in list {
        for b in arr(&g["buckets"]) {
            let (Some(id), Some(left)) = (str_of(&b["bucketId"]), num(&b["remainingFraction"]))
            else {
                continue;
            };
            if b["disabled"] == Value::Bool(true) {
                continue;
            }
            let span = agy_span(&str_of(&b["window"]).unwrap_or_default());
            let mut reset = time(&b["resetTime"]);
            // An untouched rolling window reports "now + span" as its reset; that is not a real deadline.
            if let (Some((_, len)), Some(r)) = (span, reset)
                && left == 1.0
                && b.get("description").is_none()
                && (r - requested_at - len).abs() <= 60_000
            {
                reset = None;
            }
            let kind = match span {
                Some((k, _)) => k.to_string(),
                None => str_of(&b["displayName"]).unwrap_or_else(|| "quota".into()),
            };
            let used = (1.0 - left.clamp(0.0, 1.0)) * 100.0;
            push(
                &mut out,
                format!("{kind} {}", agy_family(&id, str_of(&g["displayName"]))),
                Some(used),
                reset,
            );
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgyToken {
    pub access: String,
    pub expiry: Option<i64>,
}

pub fn agy_token(raw: &str) -> Option<AgyToken> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let t = &v["token"];
    let access = str_of(&t["access_token"])?;
    Some(AgyToken {
        access,
        expiry: time(&t["expiry"]),
    })
}

fn lenient_base64(s: &str) -> Vec<u8> {
    let clean: String = s
        .chars()
        .filter_map(|c| match c {
            '-' => Some('+'),
            '_' => Some('/'),
            c if c.is_ascii_alphanumeric() || c == '+' || c == '/' => Some(c),
            _ => None,
        })
        .collect();
    // Buffer.from drops a trailing partial byte instead of failing.
    let usable = if clean.len() % 4 == 1 {
        &clean[..clean.len() - 1]
    } else {
        &clean[..]
    };
    let engine = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );
    engine.decode(usable).unwrap_or_default()
}

fn lenient_hex(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len() / 2);
    for [a, b] in b.as_chunks::<2>().0 {
        let (Some(hi), Some(lo)) = ((*a as char).to_digit(16), (*b as char).to_digit(16)) else {
            break;
        };
        out.push((hi * 16 + lo) as u8);
    }
    out
}

pub fn decode_go_keyring(s: &str) -> String {
    if let Some(rest) = s.strip_prefix("go-keyring-base64:") {
        return String::from_utf8_lossy(&lenient_base64(rest)).into_owned();
    }
    if let Some(rest) = s.strip_prefix("go-keyring-encoded:") {
        return String::from_utf8_lossy(&lenient_hex(rest)).into_owned();
    }
    s.to_string()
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

fn probe<F>(f: F) -> Pin<Box<dyn Future<Output = Result<Option<Probe>>> + Send>>
where
    F: Future<Output = Result<Option<Probe>>> + Send + 'static,
{
    Box::pin(f)
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

async fn claude() -> Result<Option<Probe>> {
    let file = join(&home("CLAUDE_CONFIG_DIR", ".claude"), ".credentials.json");
    let Some(raw) = read_text(&file) else {
        return Ok(None);
    };
    let creds = parse(&raw)?["claudeAiOauth"].clone();
    let Some(token) = str_of(&creds["accessToken"]) else {
        return Ok(None);
    };
    let windows = Box::pin(async move {
        if let Some(at) = creds["expiresAt"].as_f64()
            && at < now() as f64
        {
            return Err(anyhow!(expired("claude")));
        }
        let auth = bearer(&token);
        let headers = [
            ("Authorization", auth.as_str()),
            ("anthropic-beta", "oauth-2025-04-20"),
        ];
        Ok(claude_windows(&json_of(
            &send("https://api.anthropic.com/api/oauth/usage", &headers, None).await?,
            &expired("claude"),
        )?))
    });
    Ok(Some(Probe {
        source: tilde(&file),
        windows,
    }))
}

async fn codex() -> Result<Option<Probe>> {
    let file = join(&home("CODEX_HOME", ".codex"), "auth.json");
    let Some(raw) = read_text(&file) else {
        return Ok(None);
    };
    let tokens = parse(&raw)?["tokens"].clone();
    let Some(token) = str_of(&tokens["access_token"]) else {
        return Ok(None);
    };
    let windows = Box::pin(async move {
        let auth = bearer(&token);
        let account = str_of(&tokens["account_id"]);
        let mut headers = vec![("Authorization", auth.as_str())];
        if let Some(a) = account.as_deref() {
            headers.push(("chatgpt-account-id", a));
        }
        Ok(codex_windows(&json_of(
            &send("https://chatgpt.com/backend-api/wham/usage", &headers, None).await?,
            &expired("codex"),
        )?))
    });
    Ok(Some(Probe {
        source: tilde(&file),
        windows,
    }))
}

struct AgyLogin {
    source: String,
    raw: String,
    project: Option<String>,
}

// T3 Code runs agy with file storage in a private profile per provider instance; use the newest one.
fn t3_agy_login() -> Option<AgyLogin> {
    let root = Path::new(&home("T3CODE_HOME", ".t3"))
        .join("userdata")
        .join("providers")
        .join("antigravity");
    let dirs = std::fs::read_dir(&root).ok()?;
    let mut best: Option<(AgyLogin, SystemTime)> = None;
    for d in dirs.flatten() {
        let name = d.file_name().to_string_lossy().into_owned();
        let dir = root.join(&name).join("antigravity-acp");
        let file = dir.join("antigravity-oauth-token");
        let Ok(raw) = std::fs::read_to_string(&file) else {
            continue;
        };
        let Ok(at) = std::fs::metadata(&file).and_then(|m| m.modified()) else {
            continue;
        };
        if best.as_ref().is_some_and(|(_, b)| *b >= at) {
            continue;
        }
        let project = std::fs::read_to_string(dir.join("acp_token.json"))
            .ok()
            .and_then(|acp| serde_json::from_str::<Value>(&acp).ok())
            .and_then(|v| str_of(&v["project_id"]));
        let short: String = name.chars().take(8).collect();
        let shown = root
            .join(format!("{short}…"))
            .join("antigravity-acp")
            .join("antigravity-oauth-token");
        best = Some((
            AgyLogin {
                source: tilde(&shown.to_string_lossy()),
                raw,
                project,
            },
            at,
        ));
    }
    best.map(|(l, _)| l)
}

fn node_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        "powerpc64" => "ppc64",
        "s390x" => "s390x",
        "riscv64" => "riscv64",
        "loongarch64" => "loong64",
        other => other,
    }
}

// Google's quota service identifies clients by user agent, so send the one agy itself uses.
static AGY_UA: LazyLock<String> = LazyLock::new(|| {
    let os = if std::env::consts::OS == "macos" {
        "darwin"
    } else {
        "linux"
    };
    format!(
        "antigravity/hub/2.24.0 (aidev_client; os_type={os}; arch={}; cl=963137146)",
        node_arch()
    )
});
const AGY_ENDPOINTS: [&str; 2] = [
    "https://daily-cloudcode-pa.googleapis.com",
    "https://cloudcode-pa.googleapis.com",
];

async fn antigravity() -> Result<Option<Probe>> {
    let stored = secret(&["service", "gemini", "username", "antigravity"]).await;
    let login = match stored {
        Some(s) => AgyLogin {
            source: "keyring gemini/antigravity".into(),
            raw: decode_go_keyring(&s),
            project: None,
        },
        None => match t3_agy_login() {
            Some(l) => l,
            None => return Ok(None),
        },
    };
    let windows = Box::pin(async move {
        let token = agy_token(&login.raw).ok_or_else(|| {
            anyhow!("Antigravity sign-in is unreadable: start agy once to sign in again")
        })?;
        if token.expiry.is_some_and(|e| e < now() + 60_000) {
            return Err(anyhow!(expired("agy")));
        }
        let auth = bearer(&token.access);
        let headers = [
            ("Authorization", auth.as_str()),
            ("User-Agent", AGY_UA.as_str()),
        ];
        let body = match &login.project {
            Some(p) => json!({ "project": p }),
            None => json!({}),
        };
        let results = futures_util::future::join_all(AGY_ENDPOINTS.iter().map(|ep| {
            let (headers, body) = (&headers, &body);
            async move {
                let at = now();
                let res = send(
                    &format!("{ep}/v1internal:retrieveUserQuotaSummary"),
                    headers,
                    Some(body),
                )
                .await?;
                Ok::<_, anyhow::Error>(antigravity_windows(&json_of(&res, &expired("agy"))?, at))
            }
        }))
        .await;
        let mut fail = None;
        for r in results {
            match r {
                Ok(w) if !w.is_empty() => return Ok(w),
                Ok(_) => {}
                Err(e) => {
                    fail.get_or_insert(e);
                }
            }
        }
        Err(fail.unwrap_or_else(|| anyhow!("Antigravity returned no quota information")))
    });
    Ok(Some(Probe {
        source: login.source,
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
    Ok(Some(Probe { source, windows }))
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
    Ok(Some(Probe { source, windows }))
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
    // vibe --setup (and T3 Code's bundled vibe-acp) store the key with Python keyring.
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
    Ok(Some(Probe { source, windows }))
}

const PROVIDERS: [Provider; 7] = [
    Provider {
        id: "claude",
        label: "Claude",
        probe: || probe(claude()),
    },
    Provider {
        id: "codex",
        label: "Codex",
        probe: || probe(codex()),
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

async fn plan(p: &Provider) -> Option<PlanUsage> {
    let base = |source: String, windows: Vec<UsageWindow>, error: Option<String>| PlanUsage {
        provider: p.id.into(),
        label: p.label.into(),
        source,
        windows,
        error,
        fetched_at: now(),
    };
    let probe = match (p.probe)().await {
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
            Ok(Ok(windows)) => base(probe.source, windows, None),
            Ok(Err(e)) => base(probe.source, Vec::new(), Some(e.to_string())),
            Err(_) => base(
                probe.source,
                Vec::new(),
                Some("usage request timed out".into()),
            ),
        },
    )
}

pub async fn plans() -> Vec<PlanUsage> {
    futures_util::future::join_all(PROVIDERS.iter().map(plan))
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
