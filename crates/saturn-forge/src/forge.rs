//! GitHub (through the gh CLI) and Forgejo (over its REST API) inboxes: repos, pull requests and issues that need you.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::future::Future;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Result, anyhow};
use futures_util::StreamExt;
use futures_util::stream;
use regex::Regex;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use saturn_base::config::ForgeAccountConfig;
use saturn_base::protocol::{
    CiState, ForgeAccount, ForgeItem, ForgeItemKind, ForgeKind, ForgeRepo, ReviewState,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

/// A ForgeRepo before it is matched to a local project and scored.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RawRepo {
    pub forge: String,
    pub name: String,
    pub url: String,
    pub clone_url: String,
    pub ci: Option<CiState>,
    pub pushed_at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fetched {
    pub account: ForgeAccount,
    pub repos: Vec<RawRepo>,
    pub items: Vec<ForgeItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedGithub {
    pub user: Option<String>,
    pub repos: Vec<RawRepo>,
    pub items: Vec<ForgeItem>,
}

fn str_of(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

fn num(v: &Value) -> Option<u64> {
    v.as_u64()
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn time(v: &Value) -> i64 {
    v.as_str().and_then(parse_date).unwrap_or(0)
}

/// Date.parse for the ISO 8601 forms forges send: full timestamps, local date-times and UTC dates.
pub fn parse_date(s: &str) -> Option<i64> {
    let s = s.trim();
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(t.timestamp_millis());
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"] {
        if let Ok(t) = chrono::NaiveDateTime::parse_from_str(s, f) {
            return t
                .and_local_timezone(chrono::Local)
                .earliest()
                .map(|t| t.timestamp_millis());
        }
    }
    let d = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
    Some(d.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis())
}

const MAX_BUFFER: usize = 32 * 1024 * 1024;

enum ExecError {
    Spawn(String),
    Failed { message: String, stderr: String },
}

struct Exec<'a> {
    cmd: &'a str,
    args: Vec<String>,
    timeout: Duration,
    env: &'a [(&'a str, &'a str)],
}

async fn read_capped<R: AsyncRead + Unpin>(r: Option<R>) -> std::io::Result<Option<Vec<u8>>> {
    let Some(r) = r else {
        return Ok(Some(Vec::new()));
    };
    let mut buf = Vec::new();
    r.take(MAX_BUFFER as u64 + 1).read_to_end(&mut buf).await?;
    Ok((buf.len() <= MAX_BUFFER).then_some(buf))
}

/// execFile: run without a shell, capture stdout and stderr, and fail on a non-zero exit, a timeout or too much output.
async fn exec(e: Exec<'_>) -> std::result::Result<String, ExecError> {
    let mut cmd = Command::new(e.cmd);
    cmd.args(&e.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (k, v) in e.env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => ExecError::Spawn(format!("spawn {} ENOENT", e.cmd)),
        _ => ExecError::Spawn(format!("spawn {} {err}", e.cmd)),
    })?;
    let failed = format!("Command failed: {} {}", e.cmd, e.args.join(" "));
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let work = async {
        let (stdout, stderr) = tokio::join!(read_capped(out), read_capped(err));
        let stderr = match stderr {
            Ok(Some(b)) => String::from_utf8_lossy(&b).into_owned(),
            Ok(None) => {
                return Err(ExecError::Failed {
                    message: "stderr maxBuffer length exceeded".into(),
                    stderr: String::new(),
                });
            }
            Err(err) => {
                return Err(ExecError::Failed {
                    message: err.to_string(),
                    stderr: String::new(),
                });
            }
        };
        let stdout = match stdout {
            Ok(Some(b)) => String::from_utf8_lossy(&b).into_owned(),
            Ok(None) => {
                return Err(ExecError::Failed {
                    message: "stdout maxBuffer length exceeded".into(),
                    stderr,
                });
            }
            Err(err) => {
                return Err(ExecError::Failed {
                    message: err.to_string(),
                    stderr,
                });
            }
        };
        Ok((stdout, stderr, child.wait().await))
    };
    // Dropping the child on a timeout or an output overflow kills it, as execFile does.
    let (stdout, stderr, status) = match tokio::time::timeout(e.timeout, work).await {
        Ok(r) => r?,
        Err(_) => {
            return Err(ExecError::Failed {
                message: failed,
                stderr: String::new(),
            });
        }
    };
    match status {
        Ok(s) if s.success() => Ok(stdout),
        Ok(_) => Err(ExecError::Failed {
            message: format!("{failed}\n{stderr}"),
            stderr,
        }),
        Err(err) => Err(ExecError::Failed {
            message: err.to_string(),
            stderr,
        }),
    }
}

fn args_of<S: AsRef<OsStr>>(args: &[S]) -> Vec<String> {
    args.iter()
        .map(|a| a.as_ref().to_string_lossy().into_owned())
        .collect()
}

/// Run a command for its stdout, failing with the first line of stderr (or of the error).
pub async fn run<S: AsRef<OsStr>>(cmd: &str, args: &[S]) -> Result<String> {
    let e = Exec {
        cmd,
        args: args_of(args),
        timeout: Duration::from_secs(30),
        env: &[],
    };
    exec(e).await.map_err(|err| {
        let msg = match err {
            ExecError::Spawn(m) => m,
            ExecError::Failed { message, stderr } => {
                if stderr.is_empty() {
                    message
                } else {
                    stderr
                }
            }
        };
        anyhow!("{}", msg.trim().split('\n').next().unwrap_or(""))
    })
}

static CLONE_ERR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)fatal|error|denied|not found").expect("valid regex"));

/// git or gh cloning: a big repo takes longer than run's 30 s, and a credential prompt would hang with no terminal.
pub async fn clone_run<S: AsRef<OsStr>>(cmd: &str, args: &[S]) -> Result<String> {
    let e = Exec {
        cmd,
        args: args_of(args),
        timeout: Duration::from_secs(15 * 60),
        env: &[("GIT_TERMINAL_PROMPT", "0")],
    };
    exec(e).await.map_err(|err| {
        let text = match err {
            ExecError::Spawn(m) => m,
            ExecError::Failed { message, stderr } => {
                if stderr.is_empty() {
                    message
                } else {
                    stderr
                }
            }
        };
        let lines: Vec<&str> = text.trim().split('\n').collect();
        let hits: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|l| CLONE_ERR.is_match(l))
            .collect();
        let msg = if hits.is_empty() {
            lines.last().copied().unwrap_or("").to_string()
        } else {
            hits.join(" ")
        };
        anyhow!("{msg}")
    })
}

pub fn ci_of(state: Option<&str>) -> Option<CiState> {
    match state.unwrap_or("").to_lowercase().as_str() {
        "success" => Some(CiState::Success),
        "failure" | "error" => Some(CiState::Failure),
        "pending" | "expected" | "warning" => Some(CiState::Pending),
        _ => None,
    }
}

static SCP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_.-]+@([^:/]+):(.+)$").expect("valid regex"));

/// "host/owner/name" for an https, ssh:// or scp-style git URL, in the URL's own case.
pub fn url_path(url: Option<&str>) -> Option<String> {
    let url = url.filter(|u| !u.is_empty())?;
    let u = url.trim();
    let mut u = match SCP.captures(u) {
        Some(c) => format!("{}/{}", &c[1], &c[2]),
        None => {
            let p = url::Url::parse(u).ok()?;
            format!("{}{}", p.host_str().unwrap_or(""), p.path())
        }
    };
    while u.ends_with('/') {
        u.pop();
    }
    if let Some(s) = u.strip_suffix(".git") {
        u.truncate(s.len());
    }
    Some(u)
}

pub fn repo_key(url: Option<&str>) -> Option<String> {
    url_path(url).map(|p| p.to_lowercase())
}

const GITHUB_QUERY: &str = r#"
query {
  viewer {
    login
    repositories(first: 60, orderBy: {field: PUSHED_AT, direction: DESC}, affiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER], isArchived: false) {
      nodes { nameWithOwner url sshUrl pushedAt defaultBranchRef { name target { ... on Commit { statusCheckRollup { state } } } } }
    }
  }
  review: search(query: "is:open is:pr review-requested:@me archived:false", type: ISSUE, first: 50) { nodes { ...PR } }
  mine: search(query: "is:open is:pr author:@me archived:false", type: ISSUE, first: 50) { nodes { ...PR } }
  issues: search(query: "is:open is:issue assignee:@me archived:false", type: ISSUE, first: 50) {
    nodes { ... on Issue { number title url updatedAt author { login } repository { nameWithOwner } labels(first: 6) { nodes { name } } } }
  }
}
fragment PR on PullRequest {
  number title url updatedAt isDraft headRefName baseRefName additions deletions reviewDecision isCrossRepository
  author { login } repository { nameWithOwner }
  labels(first: 6) { nodes { name } }
  commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }
}"#;

fn review_of(v: &Value) -> Option<ReviewState> {
    match v.as_str() {
        Some("APPROVED") => Some(ReviewState::Approved),
        Some("CHANGES_REQUESTED") => Some(ReviewState::Changes),
        Some("REVIEW_REQUIRED") => Some(ReviewState::Required),
        _ => None,
    }
}

fn label_names(list: &[Value]) -> Vec<String> {
    list.iter()
        .filter_map(|n| n["name"].as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn item(kind: ForgeItemKind, forge: &str, repo: &Value, p: &Value) -> ForgeItem {
    ForgeItem {
        kind,
        forge: forge.to_string(),
        repo: str_of(repo).unwrap_or_default(),
        number: num(&p["number"]).unwrap_or(0),
        title: str_of(&p["title"]).unwrap_or_default(),
        url: String::new(),
        author: None,
        updated_at: time(&p["updated_at"]),
        draft: false,
        branch: None,
        base: None,
        fork: false,
        additions: None,
        deletions: None,
        ci: None,
        review: None,
        labels: Vec::new(),
    }
}

pub fn parse_github(id: &str, data: &Value) -> ParsedGithub {
    let d = &data["data"];
    let viewer = &d["viewer"];
    let repos = arr(&viewer["repositories"]["nodes"])
        .iter()
        .map(|r| RawRepo {
            forge: id.to_string(),
            name: str_of(&r["nameWithOwner"]).unwrap_or_default(),
            url: str_of(&r["url"]).unwrap_or_default(),
            clone_url: str_of(&r["sshUrl"])
                .or_else(|| str_of(&r["url"]))
                .unwrap_or_default(),
            ci: ci_of(r["defaultBranchRef"]["target"]["statusCheckRollup"]["state"].as_str()),
            pushed_at: time(&r["pushedAt"]),
        })
        .filter(|r| !r.name.is_empty());
    let pr = |kind: ForgeItemKind| {
        move |p: &Value| {
            let commit = &arr(&p["commits"]["nodes"]).first().unwrap_or(&Value::Null)["commit"];
            ForgeItem {
                url: str_of(&p["url"]).unwrap_or_default(),
                author: str_of(&p["author"]["login"]),
                updated_at: time(&p["updatedAt"]),
                draft: p["isDraft"] == Value::Bool(true),
                branch: str_of(&p["headRefName"]),
                base: str_of(&p["baseRefName"]),
                fork: p["isCrossRepository"] == Value::Bool(true),
                additions: num(&p["additions"]),
                deletions: num(&p["deletions"]),
                ci: ci_of(commit["statusCheckRollup"]["state"].as_str()),
                review: review_of(&p["reviewDecision"]),
                labels: label_names(arr(&p["labels"]["nodes"])),
                ..item(kind, id, &p["repository"]["nameWithOwner"], p)
            }
        }
    };
    let issue = |p: &Value| ForgeItem {
        url: str_of(&p["url"]).unwrap_or_default(),
        author: str_of(&p["author"]["login"]),
        updated_at: time(&p["updatedAt"]),
        labels: label_names(arr(&p["labels"]["nodes"])),
        ..item(
            ForgeItemKind::Issue,
            id,
            &p["repository"]["nameWithOwner"],
            p,
        )
    };
    let items = arr(&d["review"]["nodes"])
        .iter()
        .map(pr(ForgeItemKind::Review))
        .chain(arr(&d["mine"]["nodes"]).iter().map(pr(ForgeItemKind::Pr)))
        .chain(arr(&d["issues"]["nodes"]).iter().map(issue))
        .filter(|x| !x.repo.is_empty() && x.number > 0)
        .collect();
    ParsedGithub {
        user: str_of(&viewer["login"]),
        repos: repos.collect(),
        items,
    }
}

static GH_AUTH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)auth|login|401").expect("valid regex"));

pub async fn fetch_github(acc: &ForgeAccountConfig) -> Fetched {
    fetch_github_with(acc, |cmd, args| async move { run(&cmd, &args).await }).await
}

/// fetch_github with the gh runner swapped out, for tests.
pub async fn fetch_github_with<F, Fut>(acc: &ForgeAccountConfig, exec: F) -> Fetched
where
    F: FnOnce(String, Vec<String>) -> Fut,
    Fut: Future<Output = Result<String>>,
{
    let mut account = ForgeAccount {
        id: acc.id.clone(),
        kind: ForgeKind::Github,
        host: acc.host.clone(),
        user: None,
        error: None,
    };
    let mut args: Vec<String> = vec![
        "api".into(),
        "graphql".into(),
        "-f".into(),
        format!("query={GITHUB_QUERY}"),
    ];
    if acc.host != "github.com" {
        args.extend(["--hostname".into(), acc.host.clone()]);
    }
    let parsed = async {
        let out = exec("gh".into(), args).await?;
        let v: Value = serde_json::from_str(&out)?;
        anyhow::Ok(parse_github(&acc.id, &v))
    };
    match parsed.await {
        Ok(p) => {
            account.user = p.user;
            Fetched {
                account,
                repos: p.repos,
                items: p.items,
            }
        }
        Err(e) => {
            let msg = e.to_string();
            account.error = Some(if msg.contains("ENOENT") {
                "gh is not installed".into()
            } else if GH_AUTH.is_match(&msg) {
                format!("gh is not logged in to {}: run gh auth login", acc.host)
            } else {
                msg
            });
            Fetched {
                account,
                repos: Vec::new(),
                items: Vec::new(),
            }
        }
    }
}

pub fn forge_token(acc: &ForgeAccountConfig) -> Option<String> {
    if let Some(v) = acc
        .token_env
        .as_deref()
        .and_then(|k| std::env::var(k).ok())
        .filter(|v| !v.is_empty())
    {
        let t = v.trim();
        return (!t.is_empty()).then(|| t.to_string());
    }
    let file = acc.token_file.as_deref()?;
    let t = std::fs::read_to_string(file).ok()?;
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);

pub struct ForgejoApi {
    base: String,
    token: Option<String>,
}

impl ForgejoApi {
    pub fn new(url: &str, token: Option<String>) -> Self {
        Self {
            base: format!("{}/api/v1", url.trim_end_matches('/')),
            token: token.filter(|t| !t.is_empty()),
        }
    }

    pub async fn diff(&self, path: &str) -> Result<String> {
        let mut req = CLIENT
            .get(format!("{}{path}", self.base))
            .timeout(Duration::from_secs(30));
        if let Some(t) = &self.token {
            req = req.header(AUTHORIZATION, format!("token {t}"));
        }
        let mut response = req.send().await?.error_for_status()?;
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if data.len() + chunk.len() > MAX_BUFFER {
                return Err(anyhow!("Diff exceeds 32 MiB"));
            }
            data.extend_from_slice(&chunk);
        }
        Ok(String::from_utf8_lossy(&data).into_owned())
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.call(path, "GET", None).await
    }

    pub async fn call<T: DeserializeOwned>(
        &self,
        path: &str,
        method: &str,
        body: Option<&Value>,
    ) -> Result<T> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        if let Some(t) = &self.token {
            headers.insert(AUTHORIZATION, HeaderValue::from_str(&format!("token {t}"))?);
        }
        let method = reqwest::Method::from_bytes(method.as_bytes())?;
        let mut req = CLIENT.request(method, format!("{}{path}", self.base));
        if let Some(b) = body {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            req = req.body(serde_json::to_string(b)?);
        }
        let r = req.headers(headers).send().await?;
        let status = r.status();
        if !status.is_success() {
            let text = r.text().await.unwrap_or_default();
            let tail = if text.is_empty() {
                String::new()
            } else {
                format!(": {}", text.chars().take(160).collect::<String>())
            };
            return Err(anyhow!("{} {path}{tail}", status.as_u16()));
        }
        let bytes = r.bytes().await?;
        Ok(serde_json::from_slice(if bytes.is_empty(){b"null"}else{&bytes})?)
    }
}

/// encodeURIComponent: escape everything but A-Z a-z 0-9 - _ . ! ~ * ' ( ).
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn status_ci(s: &Value) -> Option<CiState> {
    if s["total_count"].as_f64() == Some(0.0) {
        None
    } else {
        ci_of(s["state"].as_str())
    }
}

fn forgejo_item(kind: ForgeItemKind, forge: &str, p: &Value) -> ForgeItem {
    ForgeItem {
        url: str_of(&p["html_url"]).unwrap_or_default(),
        author: str_of(&p["user"]["login"]),
        draft: p["pull_request"]["draft"] == Value::Bool(true),
        labels: label_names(arr(&p["labels"])),
        ..item(kind, forge, &p["repository"]["full_name"], p)
    }
}

pub async fn fetch_forgejo(acc: &ForgeAccountConfig) -> Fetched {
    let mut account = ForgeAccount {
        id: acc.id.clone(),
        kind: ForgeKind::Forgejo,
        host: acc.host.clone(),
        user: None,
        error: None,
    };
    let Some(token) = forge_token(acc) else {
        account.error = Some(format!(
            "no token: set token_file or token_env under [forge.{}]",
            acc.id
        ));
        return Fetched {
            account,
            repos: Vec::new(),
            items: Vec::new(),
        };
    };
    let api = ForgejoApi::new(&acc.url, Some(token));
    match forgejo(&api, acc, &mut account).await {
        Ok((repos, items)) => Fetched {
            account,
            repos,
            items,
        },
        Err(e) => {
            account.error = Some(e.to_string());
            Fetched {
                account,
                repos: Vec::new(),
                items: Vec::new(),
            }
        }
    }
}

async fn forgejo(
    api: &ForgejoApi,
    acc: &ForgeAccountConfig,
    account: &mut ForgeAccount,
) -> Result<(Vec<RawRepo>, Vec<ForgeItem>)> {
    let user: Value = api.get("/user").await?;
    account.user = str_of(&user["login"]);
    let (repo_list, review, mine, issues) = tokio::try_join!(
        api.get::<Value>("/user/repos?limit=50"),
        api.get::<Value>(
            "/repos/issues/search?type=pulls&state=open&review_requested=true&limit=50"
        ),
        api.get::<Value>("/repos/issues/search?type=pulls&state=open&created=true&limit=50"),
        api.get::<Value>("/repos/issues/search?type=issues&state=open&assigned=true&limit=50"),
    )?;
    let mut live: Vec<&Value> = arr(&repo_list)
        .iter()
        .filter(|r| r["archived"] != Value::Bool(true))
        .collect();
    live.sort_by_key(|r| std::cmp::Reverse(time(&r["updated_at"])));
    let mut repos: Vec<(RawRepo, Option<String>)> = live
        .into_iter()
        .take(40)
        .map(|r| {
            let nonempty = |v: &Value| str_of(v).filter(|s| !s.is_empty());
            let repo = RawRepo {
                forge: acc.id.clone(),
                name: str_of(&r["full_name"]).unwrap_or_default(),
                url: str_of(&r["html_url"]).unwrap_or_default(),
                clone_url: nonempty(&r["ssh_url"])
                    .or_else(|| nonempty(&r["clone_url"]))
                    .unwrap_or_default(),
                ci: None,
                pushed_at: time(&r["updated_at"]),
            };
            (repo, str_of(&r["default_branch"]))
        })
        .filter(|(r, _)| !r.name.is_empty())
        .collect();
    // Owned items, not references: a closure over borrowed items makes the future fail the Send check in tokio::spawn.
    let wanted: Vec<(String, Option<String>)> = repos
        .iter()
        .map(|(r, b)| (r.name.clone(), b.clone()))
        .collect();
    let api = &api;
    let cis: Vec<Option<CiState>> = stream::iter(wanted)
        .map(|(name, branch)| async move {
            let b = branch.as_deref()?;
            let s = api
                .get::<Value>(&format!(
                    "/repos/{}/commits/{}/status",
                    name,
                    encode_uri_component(b)
                ))
                .await
                .unwrap_or(Value::Null);
            status_ci(&s)
        })
        .buffered(6)
        .collect()
        .await;
    for ((r, _), ci) in repos.iter_mut().zip(cis) {
        r.ci = ci;
    }

    let mut prs: Vec<ForgeItem> = arr(&review)
        .iter()
        .map(|n| forgejo_item(ForgeItemKind::Review, &acc.id, n))
        .chain(
            arr(&mine)
                .iter()
                .map(|n| forgejo_item(ForgeItemKind::Pr, &acc.id, n)),
        )
        .filter(|x| !x.repo.is_empty() && x.number != 0)
        .collect();
    let details: Vec<Option<(Value, Option<CiState>)>> = stream::iter(
        prs.iter()
            .take(40)
            .map(|it| (it.repo.clone(), it.number, it.ci))
            .collect::<Vec<_>>(),
    )
    .map(|(repo, number, ci0)| async move {
        let pr = api
            .get::<Value>(&format!("/repos/{repo}/pulls/{number}"))
            .await
            .ok()?;
        let ci = match pr["head"]["sha"].as_str() {
            Some(sha) => status_ci(
                &api.get::<Value>(&format!("/repos/{repo}/commits/{sha}/status"))
                    .await
                    .unwrap_or(Value::Null),
            ),
            None => ci0,
        };
        Some((pr, ci))
    })
    .buffered(6)
    .collect()
    .await;
    for (it, d) in prs.iter_mut().zip(details) {
        let Some((pr, ci)) = d else { continue };
        let head = &pr["head"];
        it.branch = str_of(&head["ref"]);
        it.base = str_of(&pr["base"]["ref"]);
        it.fork = str_of(&head["repo"]["full_name"]).as_deref() != Some(it.repo.as_str());
        it.draft = pr["draft"] == Value::Bool(true) || it.draft;
        it.additions = num(&pr["additions"]);
        it.deletions = num(&pr["deletions"]);
        it.ci = ci;
    }
    let items = prs
        .into_iter()
        .chain(
            arr(&issues)
                .iter()
                .map(|n| forgejo_item(ForgeItemKind::Issue, &acc.id, n))
                .filter(|x| !x.repo.is_empty() && x.number != 0),
        )
        .collect();
    Ok((repos.into_iter().map(|(r, _)| r).collect(), items))
}

pub fn attention(repo: &str, forge: &str, items: &[ForgeItem], ci: Option<CiState>) -> u32 {
    let mut n = if ci == Some(CiState::Failure) { 2 } else { 0 };
    for it in items {
        if it.repo != repo || it.forge != forge {
            continue;
        }
        n += match it.kind {
            ForgeItemKind::Review => 3,
            ForgeItemKind::Pr => match (it.ci, it.review) {
                (Some(CiState::Failure), _) => 3,
                (_, Some(ReviewState::Changes)) => 2,
                (_, Some(ReviewState::Approved)) => 1,
                _ => 0,
            },
            ForgeItemKind::Issue => 1,
        };
    }
    n
}

static ITEM_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/(pull|pulls|issues)/\d+$").expect("valid regex"));

pub fn merge_repos(
    raw: &[RawRepo],
    items: &[ForgeItem],
    local: &HashMap<String, String>,
    host_of: impl Fn(&str) -> String,
) -> Vec<ForgeRepo> {
    let mut out: Vec<ForgeRepo> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let key = |forge: &str, name: &str| format!("{forge}:{}", name.to_lowercase());
    for r in raw {
        let repo = ForgeRepo {
            forge: r.forge.clone(),
            name: r.name.clone(),
            url: r.url.clone(),
            clone_url: r.clone_url.clone(),
            ci: r.ci,
            pushed_at: r.pushed_at,
            project_id: None,
            attention: 0,
        };
        match seen.get(&key(&r.forge, &r.name)) {
            Some(&i) => out[i] = repo,
            None => {
                seen.insert(key(&r.forge, &r.name), out.len());
                out.push(repo);
            }
        }
    }
    for it in items {
        let k = key(&it.forge, &it.repo);
        if seen.contains_key(&k) {
            continue;
        }
        let url = ITEM_PATH.replace(&it.url, "").into_owned();
        seen.insert(k, out.len());
        out.push(ForgeRepo {
            forge: it.forge.clone(),
            name: it.repo.clone(),
            clone_url: format!("{url}.git"),
            url,
            ci: None,
            pushed_at: it.updated_at,
            project_id: None,
            attention: 0,
        });
    }
    for r in &mut out {
        r.project_id = local
            .get(&format!("{}/{}", host_of(&r.forge), r.name).to_lowercase())
            .cloned();
        r.attention = attention(&r.name, &r.forge, items, r.ci);
    }
    out.sort_by(|a, b| {
        b.attention
            .cmp(&a.attention)
            .then(b.pushed_at.cmp(&a.pushed_at))
    });
    out
}

pub async fn fast_forward(cwd: &str, head: &str, branch: &str) -> Result<Option<String>> {
    fast_forward_with(cwd, head, branch, |cmd, args| async move {
        run(&cmd, &args).await
    })
    .await
}

/// fast_forward with the git runner swapped out, for tests.
pub async fn fast_forward_with<F, Fut>(
    cwd: &str,
    head: &str,
    branch: &str,
    exec: F,
) -> Result<Option<String>>
where
    F: Fn(String, Vec<String>) -> Fut,
    Fut: Future<Output = Result<String>>,
{
    let git = |args: &[&str]| {
        let mut all = vec!["-C".to_string(), cwd.to_string()];
        all.extend(args.iter().map(|s| s.to_string()));
        let fut = exec("git".into(), all);
        async move { fut.await.map(|s| s.trim().to_string()) }
    };
    let cur = git(&["rev-parse", "HEAD"]).await?;
    if cur == head {
        return Ok(None);
    }
    let ahead = git(&["merge-base", "--is-ancestor", &cur, head])
        .await
        .is_err();
    if ahead {
        return Ok(Some(format!(
            "{branch} has local commits that are not in the pull request, so it was left as is."
        )));
    }
    if !git(&["status", "--porcelain", "--untracked-files=no"])
        .await?
        .is_empty()
    {
        return Ok(Some(format!(
            "{branch} has uncommitted changes, so it was not updated to the pull request head."
        )));
    }
    git(&["merge", "--ff-only", "-q", head]).await?;
    Ok(None)
}
