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

fn has_branch(repo: &str, branch: &str) -> bool {
    try_git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_some()
}

/// The branch new work starts from: what origin/HEAD points at, else main or master, else what is checked out.
pub fn default_branch(repo: &str) -> Option<String> {
    let origin = try_git(
        repo,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    )
    .and_then(|r| r.strip_prefix("origin/").map(Into::into));
    origin
        .into_iter()
        .chain(["main".to_string(), "master".to_string()])
        .find(|b| has_branch(repo, b))
        .or_else(|| current_branch(repo))
}

/// A branch name for a new worktree from the first words of the prompt, e.g. "saturn/fix-the-login-test".
pub fn branch_name(prompt: &str) -> String {
    let words: Vec<String> = prompt
        .split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .take(5)
        .collect();
    let name = words.join("-");
    let name = name.get(..40).unwrap_or(&name).trim_end_matches('-');
    format!("saturn/{}", if name.is_empty() { "session" } else { name })
}

/// Creates a worktree on a new branch from `base`, numbering the name until neither the branch nor the folder exists.
pub fn new_worktree(
    repo: &str,
    branch: &str,
    base: &str,
    root: &str,
) -> anyhow::Result<(String, String)> {
    let name = Path::new(repo)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = Path::new(root).join(slug(&name));
    let (b, dir) = (1..)
        .map(|n| match n {
            1 => branch.to_string(),
            n => format!("{branch}-{n}"),
        })
        .map(|b| {
            let d = parent.join(slug(&b));
            (b, d)
        })
        .find(|(b, d)| !has_branch(repo, b) && !d.exists())
        .expect("an unused name");
    std::fs::create_dir_all(&parent)?;
    let d = dir.to_string_lossy().into_owned();
    git(
        repo,
        &["worktree", "add", "-b", &b, &d, &start_point(repo, base)],
    )?;
    Ok((d, b))
}

/// A branch that only exists on origin starts from origin's copy.
fn start_point(repo: &str, base: &str) -> String {
    let remote = format!("origin/{base}");
    if has_branch(repo, base)
        || try_git(
            repo,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/remotes/{remote}"),
            ],
        )
        .is_none()
    {
        base.to_string()
    } else {
        remote
    }
}

/// Puts a removed worktree back in its folder, on its branch, or on a new one from `base` if the branch went too.
pub fn restore_worktree(repo: &str, path: &str, branch: &str, base: &str) -> anyhow::Result<()> {
    if let Some(parent) = Path::new(path).parent() {
        std::fs::create_dir_all(parent)?;
    }
    if has_branch(repo, branch) {
        git(repo, &["worktree", "add", path, branch])?;
    } else {
        git(
            repo,
            &[
                "worktree",
                "add",
                "-b",
                branch,
                path,
                &start_point(repo, base),
            ],
        )?;
    }
    Ok(())
}

/// Uncommitted changes or untracked files; a folder git cannot read counts as dirty, so it is never removed.
pub fn is_dirty(path: &str) -> bool {
    try_git(path, &["status", "--porcelain"]).is_none_or(|s| !s.is_empty())
}

/// Whether every commit on `branch` is already on `base`, so the branch holds nothing of its own.
pub fn contained_in(repo: &str, branch: &str, base: &str) -> bool {
    try_git(repo, &["rev-list", "--count", &format!("{base}..{branch}")]).as_deref() == Some("0")
}

/// Removes a clean worktree; git refuses one with changes. The branch is deleted too when `drop_branch` is set.
pub fn remove_worktree(
    repo: &str,
    path: &str,
    branch: Option<&str>,
    drop_branch: bool,
) -> anyhow::Result<()> {
    git(repo, &["worktree", "remove", path])?;
    if let (Some(b), true) = (branch, drop_branch) {
        git(repo, &["branch", "-D", b])?;
    }
    Ok(())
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
    use std::path::Path;

    #[test]
    fn slugs() {
        assert_eq!(super::slug("feat/new thing!"), "feat-new-thing");
        assert_eq!(super::slug("///"), "branch");
    }

    #[test]
    fn branch_names_come_from_the_prompt() {
        assert_eq!(
            super::branch_name("Fix the flaky login test, please now"),
            "saturn/fix-the-flaky-login-test"
        );
        assert_eq!(super::branch_name("  ?! "), "saturn/session");
        assert_eq!(super::branch_name("Ret æblet"), "saturn/ret-blet");
    }

    fn repo() -> (tempfile::TempDir, String) {
        let t = tempfile::tempdir().unwrap();
        let r = t.path().join("app");
        std::fs::create_dir(&r).unwrap();
        let r = r.to_string_lossy().into_owned();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "one",
            ],
            &["checkout", "-q", "-b", "other"],
        ] {
            super::git(&r, args).unwrap();
        }
        (t, r)
    }

    #[test]
    fn new_worktrees_get_names_of_their_own_and_go_when_clean() {
        let (t, r) = repo();
        let root = t.path().join("wt").to_string_lossy().into_owned();
        assert_eq!(super::default_branch(&r).as_deref(), Some("main"));
        let (a, ab) = super::new_worktree(&r, "saturn/fix", "main", &root).unwrap();
        let (b, bb) = super::new_worktree(&r, "saturn/fix", "main", &root).unwrap();
        assert_eq!((ab.as_str(), bb.as_str()), ("saturn/fix", "saturn/fix-2"));
        assert_ne!(a, b);
        assert!(!super::is_dirty(&a));
        assert!(super::contained_in(&r, &ab, "main"));

        std::fs::write(Path::new(&b).join("new.txt"), "x").unwrap();
        assert!(super::is_dirty(&b));
        assert!(super::remove_worktree(&r, &b, Some(&bb), true).is_err());
        assert!(Path::new(&b).exists());

        super::remove_worktree(&r, &a, Some(&ab), true).unwrap();
        assert!(!Path::new(&a).exists());
        assert!(!super::has_branch(&r, &ab));

        super::restore_worktree(&r, &a, &ab, "main").unwrap();
        assert_eq!(super::current_branch(&a).as_deref(), Some(ab.as_str()));
        super::remove_worktree(&r, &a, Some(&ab), false).unwrap();
        assert!(super::has_branch(&r, &ab));
        super::restore_worktree(&r, &a, &ab, "main").unwrap();
        assert!(Path::new(&a).join(".git").exists());
    }
}
