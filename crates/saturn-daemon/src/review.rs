//! Read a review without checking out code. Only an explicit editor action
//! creates a worktree, pinned to the revision under review.
use crate::core::{Core, R, StartInput};
use anyhow::{Context, ensure};
use saturn_base::{
    config::ForgeAccountConfig,
    git::{try_git, worktree_for},
    protocol::*,
};
use saturn_forge::forge::{self, ForgejoApi};
use serde_json::{Value, json};

struct Api {
    account: ForgeAccountConfig,
    repo: String,
}

impl Api {
    async fn get(&self, path: &str, diff: bool) -> R<String> {
        let url = format!("/repos/{}/{}", self.repo, path);
        if self.account.kind == ForgeKind::Github {
            let mut args = vec!["api", "--hostname", &self.account.host, &url];
            if diff {
                args.extend(["-H", "Accept: application/vnd.github.diff"]);
            }
            return forge::run("gh", &args).await;
        }
        let api = ForgejoApi::new(&self.account.url, forge::forge_token(&self.account));
        if diff {
            return api.diff(&url).await;
        }
        Ok(api.get::<Value>(&url).await?.to_string())
    }

    async fn pages(&self, path: &str) -> R<Vec<Value>> {
        let mut rows = Vec::new();
        let size = if self.account.kind == ForgeKind::Github {
            "per_page=50"
        } else {
            "limit=50"
        };
        for page in 1..=100 {
            let raw = self
                .get(&format!("{path}?{size}&page={page}"), false)
                .await?;
            let items: Vec<Value> = serde_json::from_str(&raw)?;
            let done = items.len() < 50;
            rows.extend(items);
            if done {
                return Ok(rows);
            }
        }
        anyhow::bail!("Too many pages to display. Open the full conversation on the host.")
    }
}

fn comment(v: &Value) -> Value {
    json!({"author":v["user"]["login"],"body":v["body"],"state":v["state"],"path":v["path"],
        "line":v["line"].as_u64().or(v["new_position"].as_u64()),"at":v["created_at"].as_str().or(v["submitted_at"].as_str())})
}

#[derive(serde::Deserialize)]
pub struct Reviewer {
    login: String,
    team: bool,
}

fn reviewer(entry: &Value, team: bool) -> Option<Value> {
    let login = if team {
        entry["slug"].as_str().or(entry["name"].as_str())
    } else {
        entry["login"].as_str()
    }?;
    Some(
        json!({"login":login,"team":team,"name":entry["name"].as_str().or(entry["full_name"].as_str())}),
    )
}

impl Core {
    fn review_item(&self, forge: &str, repo: &str, n: u64) -> R<ForgeItem> {
        self.m()
            .forge
            .items
            .iter()
            .find(|i| i.forge == forge && i.repo == repo && i.number == n)
            .cloned()
            .context("This item is no longer in Code review. Refresh and try again.")
    }

    fn review_api(&self, forge: &str, repo: &str) -> R<Api> {
        let account = self
            .config()
            .forge
            .accounts
            .into_iter()
            .find(|a| a.id == forge)
            .context("Unknown account")?;
        Ok(Api {
            account,
            repo: repo.into(),
        })
    }

    pub async fn reviewer_candidates(&self, forge: &str, repo: &str, n: u64) -> R<Value> {
        let item = self.review_item(forge, repo, n)?;
        ensure!(item.kind != ForgeItemKind::Issue, "Choose a pull request");
        let api = self.review_api(forge, repo)?;
        let (people, teams) = tokio::join!(api.pages("collaborators"), api.pages("teams"));
        let mut warnings = Vec::new();
        let mut candidates = Vec::new();
        for (result, team) in [(people, false), (teams, true)] {
            match result {
                Ok(list) => {
                    for entry in list {
                        if let Some(person) = reviewer(&entry, team) {
                            if !team && item.author.as_deref() == person["login"].as_str() {
                                continue;
                            }
                            candidates.push(person);
                        }
                    }
                }
                Err(e) => warnings.push(format!("{}: {e}", if team { "Teams" } else { "People" })),
            }
        }
        Ok(json!({"candidates":candidates,"warnings":warnings}))
    }

    pub async fn set_reviewers(
        &self,
        forge: &str,
        repo: &str,
        n: u64,
        requested: bool,
        reviewers: Vec<Reviewer>,
    ) -> R<()> {
        let item = self.review_item(forge, repo, n)?;
        ensure!(item.kind != ForgeItemKind::Issue, "Choose a pull request");
        let api = self.review_api(forge, repo)?;
        ensure!(
            (1..=15).contains(&reviewers.len()),
            "Select 1–15 reviewers per batch"
        );
        let method = if requested { "POST" } else { "DELETE" };
        let path = format!("/repos/{repo}/pulls/{n}/requested_reviewers");
        let mut users = Vec::new();
        let mut teams = Vec::new();
        for person in reviewers {
            let login = person.login;
            ensure!(
                !login.trim().is_empty()
                    && login.len() <= 255
                    && !login.contains(['/', '\\', '\0', '\n', '\r']),
                "Invalid reviewer"
            );
            ensure!(
                !requested
                    || person.team
                    || !item
                        .author
                        .as_ref()
                        .is_some_and(|author| author.eq_ignore_ascii_case(&login)),
                "The author cannot review their own pull request"
            );
            if person.team {
                teams.push(login)
            } else {
                users.push(login)
            }
        }
        if api.account.kind == ForgeKind::Github {
            let mut args = vec![
                "api".to_string(),
                "--hostname".into(),
                api.account.host,
                "--method".into(),
                method.into(),
                path,
            ];
            args.extend(github_reviewer_fields(requested, &users, &teams));
            forge::run("gh", &args).await?;
        } else {
            let body = json!({"reviewers":users,"team_reviewers":teams});
            ForgejoApi::new(&api.account.url, forge::forge_token(&api.account))
                .call::<Value>(&path, method, Some(&body))
                .await?;
        }
        Ok(())
    }

    pub async fn review_data(&self, forge: &str, repo: &str, n: u64, patch: bool) -> R<Value> {
        let item = self.review_item(forge, repo, n)?;
        let api = self.review_api(forge, repo)?;
        let github = api.account.kind == ForgeKind::Github;
        let issue = item.kind == ForgeItemKind::Issue;
        let path = if issue {
            format!("issues/{n}")
        } else {
            format!("pulls/{n}")
        };
        if patch {
            ensure!(!issue, "Issues have no diff");
            let resource = if github { path } else { format!("{path}.diff") };
            return Ok(Value::String(api.get(&resource, true).await?));
        }
        let discussion = format!("issues/{n}/comments");
        let reviews = format!("{path}/reviews");
        let commits = format!("{path}/commits");
        let inline = format!("{path}/comments");
        let optional = |enabled: bool, endpoint: String| {
            let api = &api;
            async move {
                if enabled {
                    api.pages(&endpoint).await
                } else {
                    Ok(vec![])
                }
            }
        };
        let (info, comments, reviews, commits, notes) = tokio::join!(
            api.get(&path, false),
            api.pages(&discussion),
            optional(!issue, reviews),
            optional(!issue, commits),
            optional(!issue && github, inline)
        );
        let mut warnings = Vec::new();
        let mut collect = |name: &str, result: R<Vec<Value>>| match result {
            Ok(list) => list,
            Err(e) => {
                warnings.push(format!("{name}: {e}"));
                Vec::new()
            }
        };
        let mut comments = collect("Comments", comments);
        let reviews = collect("Reviews", reviews);
        let commits = collect("Commits", commits);
        comments.extend(collect("Line comments", notes));
        if !github {
            for review in &reviews {
                if review["comments_count"].as_u64() == Some(0) {
                    continue;
                }
                if let Some(id) = review["id"].as_u64() {
                    comments.extend(collect(
                        "Line comments",
                        api.pages(&format!("{path}/reviews/{id}/comments")).await,
                    ));
                }
            }
        }
        comments.extend(reviews);
        let mut comments: Vec<_> = comments.iter().map(comment).collect();
        comments.sort_by_key(|v| v["at"].as_str().unwrap_or_default().to_owned());
        let commits:Vec<_>=commits.iter().map(|v|json!({"sha":v["sha"],"message":v["commit"]["message"],
            "author":v["author"]["login"].as_str().or(v["commit"]["author"]["name"].as_str()),"at":v["commit"]["author"]["date"]})).collect();
        let info: Value = match info {
            Ok(raw) => serde_json::from_str(&raw)?,
            Err(e) => {
                warnings.push(format!("Description: {e}"));
                Value::Null
            }
        };
        let reviewers: Vec<_> = [
            "requested_reviewers",
            "requested_teams",
            "requested_reviewers_teams",
        ]
        .iter()
        .flat_map(|key| {
            info[*key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(move |v| reviewer(v, *key != "requested_reviewers"))
        })
        .collect();
        Ok(
            json!({"reviewers":reviewers,"body":info["body"],"head":info["head"]["sha"],"comments":comments,"commits":commits,"warnings":warnings}),
        )
    }

    pub async fn review_workspace(&self, forge: &str, repo: &str, n: u64) -> R<Value> {
        let item = self.review_item(forge, repo, n)?;
        ensure!(item.kind != ForgeItemKind::Issue, "Choose a pull request");
        let (project, local) = self.local_repo(forge, repo)?;
        let branch = item.branch.as_deref().context("Missing head branch")?;
        let base = item.base.as_deref().context("Missing base branch")?;
        let source = if item.fork {
            format!("refs/pull/{n}/head")
        } else {
            format!("refs/heads/{branch}")
        };
        let prefix = format!("refs/saturn/reviews/{n}");
        let git = |args: Vec<String>| {
            let mut cmd = vec!["-C".to_string(), local.path.clone()];
            cmd.extend(args);
            async move { forge::run("git", &cmd).await }
        };
        git(vec![
            "fetch".into(),
            "--no-tags".into(),
            "--no-write-fetch-head".into(),
            "origin".into(),
            format!("+{source}:{prefix}/head"),
            format!("+refs/heads/{base}:{prefix}/base"),
        ])
        .await?;
        let sha = try_git(
            &local.path,
            &[
                "rev-parse",
                "--verify",
                &format!("{prefix}/head^{{commit}}"),
            ],
        )
        .context("Unable to read PR head")?;
        let base_sha = try_git(
            &local.path,
            &[
                "rev-parse",
                "--verify",
                &format!("{prefix}/base^{{commit}}"),
            ],
        )
        .context("Unable to read base")?;
        let diff = git(vec![
            "-c".into(),
            "core.quotePath=false".into(),
            "diff".into(),
            "--no-ext-diff".into(),
            "--no-textconv".into(),
            "--no-color".into(),
            "--find-renames".into(),
            "--src-prefix=a/".into(),
            "--dst-prefix=b/".into(),
            format!("{base_sha}...{sha}"),
            "--".into(),
        ])
        .await?;
        let name = format!("saturn/review-{n}-{}", &sha[..12]);
        if try_git(
            &local.path,
            &["rev-parse", "--verify", &format!("refs/heads/{name}")],
        )
        .is_none()
        {
            git(vec!["branch".into(), name.clone(), sha.clone()]).await?;
        }
        // Do not run saturn.toml setup from a PR when opening it for inspection.
        let root = self.paths.data.join("worktrees").join(&project.id);
        let (cwd, _) = worktree_for(&local.path, &name, &root.to_string_lossy())?;
        ensure!(
            try_git(&cwd, &["rev-parse", "HEAD"]).as_deref() == Some(&sha),
            "Review checkout has local commits. Your work was left intact."
        );
        let dirty = !git_status(&cwd)?.is_empty();
        let existing = self.store.all_sessions().into_iter().find(|s| {
            s.cwd == cwd
                && s.project_id == project.id
                && s.kind == SessionKind::Shell
                && !s.archived
                && s.status != SessionStatus::Exited
        });
        let session = match existing {
            Some(s) => s,
            None => self.start(
                &project,
                StartInput {
                    repo: Some(local.name),
                    cwd: Some(cwd),
                    title: format!("Review #{n} · {}", item.title),
                    ..Default::default()
                },
            )?,
        };
        Ok(json!({"session":session,"diff":diff,"head":sha,"dirty":dirty}))
    }
}

fn git_status(cwd: &str) -> R<String> {
    try_git(cwd, &["status", "--porcelain", "--untracked-files=no"])
        .context("Cannot verify worktree status")
}

fn github_reviewer_fields(requested: bool, users: &[String], teams: &[String]) -> Vec<String> {
    let mut args = Vec::new();
    // GitHub requires the reviewers array on DELETE even for team-only changes.
    if !requested && users.is_empty() {
        args.extend(["--raw-field".into(), "reviewers[]".into()]);
    }
    for (field, values) in [("reviewers", users), ("team_reviewers", teams)] {
        for value in values {
            args.extend(["--raw-field".into(), format!("{field}[]={value}")]);
        }
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn github_team_only_removal_sends_empty_user_array() {
        assert_eq!(
            github_reviewer_fields(false, &[], &["core".into()]),
            [
                "--raw-field",
                "reviewers[]",
                "--raw-field",
                "team_reviewers[]=core"
            ]
        );
    }
    #[test]
    fn github_requests_use_logins_and_team_slugs() {
        let team = reviewer(&json!({"slug":"my-team","name":"My Team"}), true).unwrap();
        assert_eq!(team["login"], "my-team");
        assert_eq!(
            github_reviewer_fields(true, &["alice".into(), "bob".into()], &["my-team".into()]),
            [
                "--raw-field",
                "reviewers[]=alice",
                "--raw-field",
                "reviewers[]=bob",
                "--raw-field",
                "team_reviewers[]=my-team"
            ]
        );
    }
}
