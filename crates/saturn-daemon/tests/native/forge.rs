use super::http::Server;
use super::*;
use axum::{
    Json, Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};

async fn forgejo(
    State(writes): State<mpsc::UnboundedSender<Value>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let base = format!("http://{}", headers["host"].to_str().unwrap());
    let path = uri
        .path_and_query()
        .unwrap()
        .as_str()
        .strip_prefix("/api/v1/")
        .unwrap_or("");
    if method != Method::GET {
        if headers.get("authorization").and_then(|v| v.to_str().ok())
            != Some("token local-test-value")
        {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let payload: Value = serde_json::from_slice(&body).unwrap();
        let _ = writes.send(json!({"method":method.as_str(),"path":path,"payload":payload}));
        return if path.ends_with("requested_reviewers") {
            StatusCode::NO_CONTENT.into_response()
        } else {
            Json(json!({})).into_response()
        };
    }
    let result = match path {
        "user" => json!({"login":"me"}),
        "user/repos?limit=50" => {
            json!([{"full_name":"o/demo","html_url":format!("{base}/o/demo"),"clone_url":format!("{base}/o/demo.git"),"updated_at":"2026-11-24T00:00:00Z","default_branch":"main"}])
        }
        "repos/issues/search?type=pulls&state=open&review_requested=true&limit=50" => json!([
            {"number":7,"title":"Speed up cache","html_url":format!("{base}/o/demo/pulls/7"),"user":{"login":"ann"},"updated_at":"2026-11-24T00:00:00Z","labels":[],"repository":{"full_name":"o/demo"},"pull_request":{}}
        ]),
        "repos/issues/search?type=pulls&state=open&created=true&limit=50" => json!([]),
        "repos/issues/search?type=issues&state=open&assigned=true&limit=50" => json!([
            {"number":3,"title":"Docs typo","html_url":format!("{base}/o/demo/issues/3"),"user":{"login":"bo"},"updated_at":"2026-11-23T00:00:00Z","labels":[],"repository":{"full_name":"o/demo"}}
        ]),
        "repos/o/demo/commits/main/status" => json!({"state":"success","total_count":1}),
        "repos/o/demo/commits/abc/status" => json!({"state":"pending","total_count":1}),
        "repos/o/demo/issues/7/comments?limit=50&page=1" => {
            json!([{"body":"Why cache?","user":{"login":"bo"}}])
        }
        "repos/o/demo/pulls/7/reviews?limit=50&page=1" => {
            json!([{"state":"APPROVED","user":{"login":"amy"},"comments_count":0}])
        }
        "repos/o/demo/pulls/7/commits?limit=50&page=1" => {
            json!([{"sha":"abc","commit":{"message":"Cache data","author":{"name":"ann"}}}])
        }
        "repos/o/demo/collaborators?limit=50&page=1" => {
            json!([{"login":"ann"},{"login":"bo","full_name":"Bo"}])
        }
        "repos/o/demo/teams?limit=50&page=1" => json!([{"name":"infra"}]),
        "repos/o/demo/pulls/7" => {
            json!({"requested_reviewers":[{"login":"bo"}],"requested_reviewers_teams":[{"name":"infra"}],"body":"Cache **data**","head":{"ref":"feat/cache","sha":"abc","repo":{"full_name":"o/demo"}},"base":{"ref":"main"},"additions":1,"deletions":0})
        }
        "repos/o/demo/pulls/7.diff" => return "diff --git a/src/a.js b/src/a.js\n".into_response(),
        _ => return (StatusCode::NOT_FOUND, Json(json!({"message":"not found"}))).into_response(),
    };
    Json(result).into_response()
}

fn names<'a>(list: &'a Value, property: &str) -> Vec<&'a str> {
    rows(list)
        .iter()
        .map(|item| string(&item[property]))
        .collect()
}

#[tokio::test]
async fn forgejo_review_with_local_branch_wiki_and_preserved_workspace_edits() -> Result<()> {
    let (writes, mut rx) = mpsc::unbounded_channel();
    let server = Server::serve(Router::new().fallback(forgejo).with_state(writes)).await?;
    let url = &server.url;
    let home = Home::new("forge").await?;
    let origin = home.path().join("origin.git");
    let other = home.path().join("other");
    home.git(&["clone", "-q", ".", other.to_str().unwrap()])
        .await?;
    home.git_at(&other, &["checkout", "-q", "-b", "feat/cache"])
        .await?;
    fs::write(
        other.join("src/a.js"),
        "export const x = 1;\nexport const cache = new Map();\n",
    )?;
    home.git_at(&other, &["commit", "-qam", "cache"]).await?;
    home.git_at(
        &other,
        &["clone", "--bare", "-q", ".", origin.to_str().unwrap()],
    )
    .await?;
    let remote = format!("{url}/o/demo.git");
    home.git(&["remote", "add", "origin", &remote]).await?;
    home.git(&[
        "config",
        &format!("url.{}.insteadOf", origin.display()),
        &remote,
    ])
    .await?;
    let d = home.open().await?;
    d.home.append_config(&format!(
        "[forge.home]\nkind='forgejo'\nurl='{url}'\ntoken_env='SATURN_IT_FORGE'"
    ))?;
    let mut events = d.events("forge.changed");
    assert_eq!(
        d.call("forge.get", json!({"refresh":true})).await?["loading"],
        true
    );
    let status = events.next(|st| st["loading"] == false).await?;
    assert_eq!(
        status["accounts"],
        json!([{"id":"home","kind":"forgejo","host":url.trim_start_matches("http://"),"user":"me","error":null}])
    );
    assert_eq!(status["repos"][0]["name"], "o/demo");
    assert_eq!(status["repos"][0]["projectId"], d.project);
    assert_eq!(status["repos"][0]["attention"], 4);
    assert_eq!(status["repos"][0]["ci"], "success");
    assert_eq!(names(&status["items"], "kind"), ["review", "issue"]);
    assert_eq!(status["items"][0]["number"], 7);
    assert_eq!(status["items"][1]["number"], 3);
    check_wiki_and_task(&d).await?;
    let target = json!({"forge":"home","repo":"o/demo","number":7});
    let details = d.call("forge.detail", target.clone()).await?;
    assert_eq!(details["body"], "Cache **data**");
    assert_eq!(names(&details["reviewers"], "login"), ["bo", "infra"]);
    assert_eq!(details["warnings"], json!([]));
    assert_eq!(details["commits"][0]["message"], "Cache data");
    assert_eq!(names(&details["comments"], "author"), ["bo", "amy"]);
    let candidates = d.call("forge.reviewerCandidates", target.clone()).await?;
    assert_eq!(names(&candidates["candidates"], "login"), ["bo", "infra"]);
    let mut change = target.clone();
    change["requested"] = json!(true);
    change["reviewers"] = candidates["candidates"].clone();
    for (number, reason) in [(8, "no longer"), (3, "pull request")] {
        let mut bad = change.clone();
        bad["number"] = json!(number);
        d.denied("forge.setReviewers", bad, reason).await?;
    }
    let mut author = change.clone();
    author["reviewers"] = json!([{"login":"Ann","team":false}]);
    d.denied("forge.setReviewers", author, "author").await?;
    for (requested, method) in [(true, "POST"), (false, "DELETE")] {
        change["requested"] = json!(requested);
        d.call("forge.setReviewers", change.clone()).await?;
        let request = timeout(LIMIT, rx.recv()).await?.unwrap();
        assert_eq!(
            request,
            json!({"method":method,"path":"repos/o/demo/pulls/7/requested_reviewers","payload":{"reviewers":["bo"],"team_reviewers":["infra"]}})
        );
    }
    assert!(string(&d.call("forge.patch", target.clone()).await?).contains("diff --git"));
    d.denied(
        "forge.workspace",
        json!({"forge":"home","repo":"o/demo","number":8}),
        "no longer",
    )
    .await?;
    let workspace = d.call("forge.workspace", target.clone()).await?;
    assert!(string(&workspace["diff"]).contains("+export const cache"));
    assert_eq!(workspace["dirty"], false);
    let cwd = Path::new(string(&workspace["session"]["cwd"]));
    assert_ne!(cwd, d.home.repo);
    let file = cwd.join("src/a.js");
    let original = fs::read_to_string(&file)?;
    assert!(original.contains("export const cache"));
    fs::write(&file, format!("{original}// local edit"))?;
    let again = d.call("forge.workspace", target.clone()).await?;
    assert_eq!(again["dirty"], true);
    assert_eq!(again["session"]["id"], workspace["session"]["id"]);
    assert!(fs::read_to_string(&file)?.contains("// local edit"));
    assert!(!fs::read_to_string(d.home.repo.join("src/a.js"))?.contains("cache"));
    let opened = d
        .call(
            "forge.open",
            json!({"forge":"home","repo":"o/demo","number":7,"mode":"review"}),
        )
        .await?;
    assert_eq!(opened["projectId"], d.project);
    assert_eq!(opened["branch"], "feat/cache");
    assert!(
        Path::new(string(&opened["session"]["cwd"]))
            .starts_with(d.home.path().join("data/worktrees"))
    );
    assert!(
        fs::read_to_string(string(&opened["diffFile"]))?
            .contains("+export const cache = new Map();")
    );
    d.call("forge.approve", target).await?;
    assert_eq!(
        timeout(LIMIT, rx.recv()).await?.unwrap(),
        json!({"method":"POST","path":"repos/o/demo/pulls/7/reviews","payload":{"event":"APPROVED","body":""}})
    );
    d.denied(
        "forge.open",
        json!({"forge":"home","repo":"o/demo","number":99,"mode":"shell"}),
        "not in the Forge cache",
    )
    .await?;
    d.stop().await
}

async fn check_wiki_and_task(d: &Daemon) -> Result<()> {
    let path = d.home.path().join("wiki");
    let wiki=d.call("wiki.setup",json!({"path":path,"prAuto":true,"maintainerAt":null,"maintainerRun":"echo --model {model} {prompt}","maintainerModel":"wiki-test"})).await?;
    assert_eq!(wiki["maintainer"]["prAuto"], true);
    assert_eq!(wiki["maintainer"]["model"], "wiki-test");
    let bot = d.call("wiki.maintain", json!({})).await?;
    assert_eq!(bot["model"], "wiki-test");
    let args = names_of_command(&bot);
    assert!(args.contains("--model wiki-test") && args.contains("\"o/demo\",7,\"review\""));
    assert!(!args.contains("\"o/demo\",3"));
    d.call(
        "wiki.setup",
        json!({"path":path,"prAuto":false,"maintainerRun":null}),
    )
    .await?;
    d.denied("wiki.maintain", json!({}), "no maintainer command")
        .await?;
    let task = d
        .call(
            "board.create",
            json!({"project":d.project,"title":"Speed up cache","status":"doing"}),
        )
        .await?;
    let linked = d
        .call("board.update", json!({"ref":task["ref"],"pr":"#7"}))
        .await?;
    assert_eq!(linked["status"], "doing");
    assert_eq!(linked["column"], "ci");
    assert_eq!(linked["pr"]["repo"], "o/demo");
    assert_eq!(linked["pr"]["number"], 7);
    assert_eq!(linked["pr"]["ci"], "pending");
    assert!(fs::read_to_string(string(&linked["path"]))?.contains("pr: 7\n"));
    let cleared = d
        .call("board.update", json!({"ref":task["ref"],"pr":""}))
        .await?;
    assert_eq!(cleared["column"], "doing");
    assert!(cleared["pr"].is_null());
    Ok(())
}

fn names_of_command(bot: &Value) -> String {
    rows(&bot["command"])
        .iter()
        .map(string)
        .collect::<Vec<_>>()
        .join(" ")
}
