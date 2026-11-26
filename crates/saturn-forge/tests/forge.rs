use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use saturn_base::config::ForgeAccountConfig;
use saturn_base::protocol::{CiState, ForgeItemKind, ForgeKind, ReviewState};
use saturn_forge::forge::*;
use serde_json::{Value, json};

fn gh() -> ForgeAccountConfig {
    ForgeAccountConfig {
        id: "github".into(),
        kind: ForgeKind::Github,
        host: "github.com".into(),
        url: "https://github.com".into(),
        token_file: None,
        token_env: None,
    }
}

fn gh_data() -> Value {
    json!({
      "data": {
        "viewer": {
          "login": "me",
          "repositories": {
            "nodes": [
              { "nameWithOwner": "me/app", "url": "https://github.com/me/app", "sshUrl": "git@github.com:me/app.git", "pushedAt": "2026-11-20T10:00:00Z", "defaultBranchRef": { "name": "main", "target": { "statusCheckRollup": { "state": "FAILURE" } } } },
              { "nameWithOwner": "me/quiet", "url": "https://github.com/me/quiet", "sshUrl": "git@github.com:me/quiet.git", "pushedAt": "2026-11-24T10:00:00Z", "defaultBranchRef": null }
            ]
          }
        },
        "review": {
          "nodes": [{
            "number": 12, "title": "Add retries", "url": "https://github.com/org/lib/pull/12", "updatedAt": "2026-11-24T09:00:00Z", "isDraft": false,
            "headRefName": "retries", "baseRefName": "main", "additions": 40, "deletions": 3, "reviewDecision": "REVIEW_REQUIRED", "isCrossRepository": true,
            "author": { "login": "ann" }, "repository": { "nameWithOwner": "org/lib" }, "labels": { "nodes": [{ "name": "perf" }] },
            "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "PENDING" } } }] }
          }]
        },
        "mine": {
          "nodes": [
            {
              "number": 5, "title": "Fix login", "url": "https://github.com/me/app/pull/5", "updatedAt": "2026-11-23T09:00:00Z", "isDraft": true,
              "headRefName": "fix-login", "baseRefName": "main", "additions": 2, "deletions": 2, "reviewDecision": "CHANGES_REQUESTED", "isCrossRepository": false,
              "author": { "login": "me" }, "repository": { "nameWithOwner": "me/app" }, "labels": { "nodes": [] },
              "commits": { "nodes": [{ "commit": { "statusCheckRollup": null } }] }
            },
            {}
          ]
        },
        "issues": { "nodes": [{ "number": 9, "title": "Docs", "url": "https://github.com/me/app/issues/9", "updatedAt": "2026-11-22T09:00:00Z", "author": null, "repository": { "nameWithOwner": "me/app" }, "labels": { "nodes": [] } }] }
      }
    })
}

#[test]
fn normalizes_remote_urls() {
    assert_eq!(
        repo_key(Some("git@github.com:Me/App.git")).as_deref(),
        Some("github.com/me/app")
    );
    assert_eq!(
        repo_key(Some("https://github.com/me/app")).as_deref(),
        Some("github.com/me/app")
    );
    assert_eq!(
        repo_key(Some("ssh://git@codeberg.org:2222/me/app.git")).as_deref(),
        Some("codeberg.org/me/app")
    );
    assert_eq!(
        repo_key(Some("https://user:pw@git.example.com/me/app.git/")).as_deref(),
        Some("git.example.com/me/app")
    );
    assert_eq!(repo_key(Some("not a url")), None);
    assert_eq!(repo_key(None), None);
    assert_eq!(
        url_path(Some("git@github.com:Me/App.git")).as_deref(),
        Some("github.com/Me/App")
    );
}

#[test]
fn maps_ci_states() {
    let got = [
        ci_of(Some("SUCCESS")),
        ci_of(Some("ERROR")),
        ci_of(Some("expected")),
        ci_of(Some("warning")),
        ci_of(None),
    ];
    assert_eq!(
        got,
        [
            Some(CiState::Success),
            Some(CiState::Failure),
            Some(CiState::Pending),
            Some(CiState::Pending),
            None
        ]
    );
}

#[test]
fn parses_the_github_query() {
    let r = parse_github("github", &gh_data());
    assert_eq!(r.user.as_deref(), Some("me"));
    assert_eq!(
        (
            r.repos[0].name.as_str(),
            r.repos[0].ci,
            r.repos[0].clone_url.as_str()
        ),
        (
            "me/app",
            Some(CiState::Failure),
            "git@github.com:me/app.git"
        )
    );
    assert_eq!(r.repos[1].ci, None);
    assert_eq!(r.items.len(), 3);
    let a = &r.items[0];
    assert_eq!(
        (
            a.kind,
            a.repo.as_str(),
            a.branch.as_deref(),
            a.fork,
            a.ci,
            a.review
        ),
        (
            ForgeItemKind::Review,
            "org/lib",
            Some("retries"),
            true,
            Some(CiState::Pending),
            Some(ReviewState::Required)
        )
    );
    assert_eq!(
        (a.labels.clone(), a.author.as_deref()),
        (vec!["perf".to_string()], Some("ann"))
    );
    let b = &r.items[1];
    assert_eq!(
        (b.kind, b.draft, b.review, b.ci),
        (ForgeItemKind::Pr, true, Some(ReviewState::Changes), None)
    );
    let c = &r.items[2];
    assert_eq!(
        (c.kind, c.number, c.author.as_deref()),
        (ForgeItemKind::Issue, 9, None)
    );
}

#[tokio::test]
async fn runs_gh_and_explains_a_missing_login() {
    let calls: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    let seen = calls.clone();
    let acc = ForgeAccountConfig {
        host: "ghe.example.com".into(),
        ..gh()
    };
    let ok = fetch_github_with(&acc, |cmd, args| async move {
        let mut all = vec![cmd];
        all.extend(args);
        seen.lock().unwrap().push(all);
        Ok(gh_data().to_string())
    })
    .await;
    let call = calls.lock().unwrap()[0].clone();
    assert_eq!(call[..3], ["gh", "api", "graphql"]);
    assert_eq!(call[call.len() - 2..], ["--hostname", "ghe.example.com"]);
    assert_eq!(ok.account.user.as_deref(), Some("me"));

    let bad = fetch_github_with(&gh(), |_, _| async {
        Err(anyhow::anyhow!("HTTP 401: Bad credentials"))
    })
    .await;
    assert!(
        bad.account
            .error
            .as_deref()
            .unwrap_or("")
            .contains("gh auth login")
    );
    assert!(bad.items.is_empty());

    let missing = fetch_github_with(&gh(), |cmd, args| async move {
        run(&format!("saturn-no-such-{cmd}"), &args).await
    })
    .await;
    assert_eq!(
        missing.account.error.as_deref(),
        Some("gh is not installed")
    );
}

fn routes() -> HashMap<&'static str, Value> {
    HashMap::from([
        ("/api/v1/user", json!({ "login": "me" })),
        (
            "/api/v1/user/repos?limit=50",
            json!([
              { "full_name": "me/site", "html_url": "https://code.example/me/site", "ssh_url": "git@code.example:me/site.git", "updated_at": "2026-11-20T00:00:00Z", "default_branch": "main" },
              { "full_name": "me/old", "archived": true }
            ]),
        ),
        (
            "/api/v1/repos/issues/search?type=pulls&state=open&review_requested=true&limit=50",
            json!([{ "number": 4, "title": "Theme", "html_url": "https://code.example/me/site/pulls/4", "user": { "login": "bo" }, "updated_at": "2026-11-21T00:00:00Z", "labels": [{ "name": "ui" }], "repository": { "full_name": "me/site" }, "pull_request": { "draft": false } }]),
        ),
        (
            "/api/v1/repos/issues/search?type=pulls&state=open&created=true&limit=50",
            json!([]),
        ),
        (
            "/api/v1/repos/issues/search?type=issues&state=open&assigned=true&limit=50",
            json!([{ "number": 2, "title": "Broken link", "html_url": "https://code.example/me/site/issues/2", "user": { "login": "cy" }, "updated_at": "2026-11-19T00:00:00Z", "labels": [], "repository": { "full_name": "me/site" } }]),
        ),
        (
            "/api/v1/repos/me/site/commits/main/status",
            json!({ "state": "success", "total_count": 1 }),
        ),
        (
            "/api/v1/repos/me/site/pulls/4",
            json!({ "head": { "ref": "theme", "sha": "abc", "repo": { "full_name": "bo/site" } }, "base": { "ref": "main" }, "additions": 9, "deletions": 1 }),
        ),
        (
            "/api/v1/repos/me/site/commits/abc/status",
            json!({ "state": "failure", "total_count": 2 }),
        ),
    ])
}

/// A stand-in Forgejo on localhost that answers the routes above and records each request's auth header and path.
async fn mock_forgejo() -> (String, Arc<Mutex<Vec<String>>>) {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    let routes = Arc::new(routes());
    let app = axum::Router::new().fallback(move |uri: Uri, headers: HeaderMap| {
        let (log, routes) = (log.clone(), routes.clone());
        async move {
            let path = uri
                .path_and_query()
                .map(|p| p.as_str().to_string())
                .unwrap_or_default();
            let auth = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("undefined")
                .to_string();
            log.lock()
                .unwrap()
                .push(format!("{auth} {}", path.trim_start_matches("/api/v1")));
            let res: Response = match routes.get(path.as_str()) {
                Some(body) => axum::Json(body.clone()).into_response(),
                None => (StatusCode::NOT_FOUND, "nope").into_response(),
            };
            res
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}/"), seen)
}

#[tokio::test]
async fn reads_a_forgejo_instance_over_its_api() {
    let (url, seen) = mock_forgejo().await;
    let dir = tempfile::tempdir().unwrap();
    let token = dir.path().join("token");
    std::fs::write(&token, "tok\n").unwrap();
    let acc = ForgeAccountConfig {
        id: "home".into(),
        kind: ForgeKind::Forgejo,
        host: "code.example".into(),
        url,
        token_file: Some(token.to_string_lossy().into()),
        token_env: None,
    };
    let r = fetch_forgejo(&acc).await;
    assert_eq!(
        (r.account.user.as_deref(), r.account.error.as_deref()),
        (Some("me"), None)
    );
    let pushed = chrono::DateTime::parse_from_rfc3339("2026-11-20T00:00:00Z")
        .unwrap()
        .timestamp_millis();
    assert_eq!(
        r.repos,
        [RawRepo {
            forge: "home".into(),
            name: "me/site".into(),
            url: "https://code.example/me/site".into(),
            clone_url: "git@code.example:me/site.git".into(),
            ci: Some(CiState::Success),
            pushed_at: pushed
        }]
    );
    let a = &r.items[0];
    assert_eq!(
        (
            a.kind,
            a.branch.as_deref(),
            a.base.as_deref(),
            a.fork,
            a.ci,
            a.additions
        ),
        (
            ForgeItemKind::Review,
            Some("theme"),
            Some("main"),
            true,
            Some(CiState::Failure),
            Some(9)
        )
    );
    assert_eq!(a.labels, ["ui"]);
    assert_eq!(
        (r.items[1].kind, r.items[1].number),
        (ForgeItemKind::Issue, 2)
    );
    let seen = seen.lock().unwrap().clone();
    assert!(!seen.is_empty());
    assert!(seen.iter().all(|s| s.starts_with("token tok ")), "{seen:?}");

    let none = fetch_forgejo(&ForgeAccountConfig {
        token_file: None,
        ..acc
    })
    .await;
    assert!(
        none.account
            .error
            .as_deref()
            .unwrap_or("")
            .contains("no token")
    );
}

#[tokio::test]
async fn forgejo_api_reports_status_and_path() {
    let (url, _) = mock_forgejo().await;
    let err = ForgejoApi::new(&url, None)
        .get::<Value>("/missing")
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "404 /missing: nope");
}

#[test]
fn forge_token_prefers_the_env_var() {
    let path = std::env::var("PATH").unwrap_or_default();
    let acc = ForgeAccountConfig {
        token_env: Some("PATH".into()),
        token_file: Some("/nonexistent".into()),
        ..gh()
    };
    assert_eq!(
        forge_token(&acc),
        Some(path.trim().to_string()).filter(|p| !p.is_empty())
    );
    let acc = ForgeAccountConfig {
        token_env: Some("SATURN_FORGE_TEST_UNSET_VAR".into()),
        token_file: Some("/nonexistent".into()),
        ..gh()
    };
    assert_eq!(forge_token(&acc), None);
}

#[test]
fn sorts_repos_by_what_needs_you_and_links_local_projects() {
    let ParsedGithub { repos, items, .. } = parse_github("github", &gh_data());
    let local = HashMap::from([("github.com/me/app".to_string(), "p1".to_string())]);
    let merged = merge_repos(&repos, &items, &local, |_| "github.com".into());
    let got: Vec<(&str, u32, Option<&str>)> = merged
        .iter()
        .map(|r| (r.name.as_str(), r.attention, r.project_id.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            ("me/app", 5, Some("p1")),
            ("org/lib", 3, None),
            ("me/quiet", 0, None)
        ]
    );
    assert_eq!(merged[1].url, "https://github.com/org/lib");
    assert_eq!(attention("me/app", "other", &items, None), 0);
}

#[tokio::test]
async fn run_reports_the_first_stderr_line() {
    assert_eq!(run("sh", &["-c", "printf hi"]).await.unwrap(), "hi");
    let err = run("sh", &["-c", "echo first >&2; echo second >&2; exit 3"])
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "first");
    let err = run("sh", &["-c", "exit 1"]).await.unwrap_err();
    assert_eq!(err.to_string(), "Command failed: sh -c exit 1");
    let err = clone_run(
        "sh",
        &[
            "-c",
            "echo Cloning >&2; echo 'fatal: repository not found' >&2; exit 128",
        ],
    )
    .await
    .unwrap_err();
    assert_eq!(err.to_string(), "fatal: repository not found");
    let err = clone_run("sh", &["-c", "echo one >&2; echo last >&2; exit 1"])
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "last");
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit(cwd: &Path, file: &str, text: &str) -> String {
    std::fs::write(cwd.join(file), text).unwrap();
    git(cwd, &["add", file]);
    git(cwd, &["commit", "-qm", file]);
    git(cwd, &["rev-parse", "HEAD"])
}

#[tokio::test]
async fn fast_forward_moves_a_stale_branch_and_leaves_local_work_alone() {
    let tmp = tempfile::Builder::new()
        .prefix("saturn-ff-")
        .tempdir()
        .unwrap();
    let dir = tmp.path();
    let cwd = dir.to_string_lossy().to_string();
    git(dir, &["init", "-q", "-b", "main"]);
    let base = commit(dir, "a", "1");
    let head = commit(dir, "b", "2");
    git(dir, &["reset", "-q", "--hard", &base]);

    assert_eq!(fast_forward(&cwd, &head, "main").await.unwrap(), None);
    assert_eq!(git(dir, &["rev-parse", "HEAD"]), head);
    assert_eq!(fast_forward(&cwd, &head, "main").await.unwrap(), None);

    git(dir, &["reset", "-q", "--hard", &base]);
    std::fs::write(dir.join("a"), "dirty").unwrap();
    assert!(
        fast_forward(&cwd, &head, "main")
            .await
            .unwrap()
            .unwrap_or_default()
            .contains("uncommitted changes")
    );
    assert_eq!(git(dir, &["rev-parse", "HEAD"]), base);

    git(dir, &["checkout", "-q", "--", "a"]);
    commit(dir, "c", "mine");
    assert!(
        fast_forward(&cwd, &head, "main")
            .await
            .unwrap()
            .unwrap_or_default()
            .contains("local commits")
    );
}
