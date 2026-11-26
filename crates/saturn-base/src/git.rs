use std::path::Path;
use std::process::{Command, Stdio};

pub fn git(cwd: &str, args: &[&str]) -> anyhow::Result<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        anyhow::bail!("Command failed: git {}\n{err}", args.join(" "));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn try_git(cwd: &str, args: &[&str]) -> Option<String> {
    git(cwd, args).ok()
}

pub fn is_repo(path: &str) -> bool {
    try_git(path, &["rev-parse", "--is-inside-work-tree"]).as_deref() == Some("true")
}

pub fn current_branch(path: &str) -> Option<String> {
    try_git(path, &["symbolic-ref", "--quiet", "--short", "HEAD"])
}

pub fn branches(path: &str) -> Vec<String> {
    let Some(out) = try_git(
        path,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname:short)",
            "refs/heads",
            "refs/remotes",
        ],
    ) else {
        return vec![];
    };
    let mut list: Vec<String> = Vec::new();
    for b in out.lines() {
        if b.is_empty() || b.ends_with("/HEAD") {
            continue;
        }
        let b = b
            .strip_prefix("origin/")
            .filter(|r| !r.is_empty())
            .unwrap_or(b);
        if !list.iter().any(|x| x == b) {
            list.push(b.to_string());
        }
    }
    list
}

#[derive(Clone, Debug, PartialEq)]
pub struct Worktree {
    pub path: String,
    pub branch: Option<String>,
}

pub fn worktrees(path: &str) -> Vec<Worktree> {
    let Some(out) = try_git(path, &["worktree", "list", "--porcelain"]) else {
        return vec![];
    };
    let mut list: Vec<Worktree> = Vec::new();
    for line in out.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            list.push(Worktree {
                path: p.into(),
                branch: None,
            });
        } else if let (Some(b), Some(cur)) = (line.strip_prefix("branch "), list.last_mut()) {
            cur.branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).into());
        }
    }
    list
}

pub fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.chars() {
        if c.is_alphanumeric() || c == '_' || c == '.' || c == '-' {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let t = out.trim_matches('-');
    if t.is_empty() {
        "branch".into()
    } else {
        t.into()
    }
}

pub fn worktree_for(repo: &str, branch: &str, root: &str) -> anyhow::Result<(String, bool)> {
    if let Some(w) = worktrees(repo)
        .into_iter()
        .find(|w| w.branch.as_deref() == Some(branch))
    {
        return Ok((w.path, false));
    }
    let name = Path::new(repo)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = Path::new(root).join(slug(&name)).join(slug(branch));
    let d = dir.to_string_lossy().into_owned();
    if dir.exists() {
        return Ok((d, false));
    }
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let local = try_git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    );
    let remote = if local.is_some() {
        None
    } else {
        try_git(
            repo,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/remotes/origin/{branch}"),
            ],
        )
    };
    if local.is_some() {
        git(repo, &["worktree", "add", &d, branch])?;
    } else if remote.is_some() {
        git(
            repo,
            &[
                "worktree",
                "add",
                "--track",
                "-b",
                branch,
                &d,
                &format!("origin/{branch}"),
            ],
        )?;
    } else {
        git(repo, &["worktree", "add", "-b", branch, &d])?;
    }
    Ok((d, true))
}

pub fn remote_url(path: &str, remote: &str) -> Option<String> {
    try_git(path, &["remote", "get-url", remote])
}

pub fn remote_urls(path: &str, remote: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for u in [
        remote_url(path, remote),
        try_git(path, &["config", "--get", &format!("remote.{remote}.url")]),
    ]
    .into_iter()
    .flatten()
    {
        if !u.is_empty() && !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn slugs() {
        assert_eq!(super::slug("feat/new thing!"), "feat-new-thing");
        assert_eq!(super::slug("///"), "branch");
    }
}
