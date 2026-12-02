//! The worktrees saturnd makes for sessions: a fresh one per session, the cleanup that removes them once nothing
//! needs them, and bringing one back when its archived session is opened again.

use std::path::{Path, PathBuf};

use saturn_base::git::{
    branch_name, contained_in, default_branch, is_dirty, is_repo, new_worktree, remove_worktree,
    restore_worktree, try_git, worktrees,
};
use saturn_base::protocol::{Project, Session, WorktreeInfo, Worktrees};

use crate::core::{Core, R};
use crate::util::{exists, now};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const CLEAN_EVERY_MS: i64 = 60 * 60 * 1000;
const LAST_CLEAN: &str = "worktrees.lastClean";

fn inside(s: &Session, path: &str) -> bool {
    Path::new(&s.cwd).starts_with(path)
}

fn modified(path: &str) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

impl Core {
    pub fn worktree_root(&self, p: &Project) -> PathBuf {
        self.paths.data.join("worktrees").join(&p.id)
    }

    /// A worktree of its own on a branch named from the prompt, started from `base` or the repo's default branch.
    pub fn fresh_worktree(
        &self,
        p: &Project,
        repo: Option<&str>,
        base: Option<&str>,
        prompt: &str,
    ) -> R<String> {
        let r = self.repo_path(p, repo)?;
        anyhow::ensure!(
            is_repo(&r.path),
            "{} is not a git repo, so it has no worktrees",
            r.path
        );
        let base = base
            .filter(|b| !b.is_empty())
            .map(Into::into)
            .or_else(|| default_branch(&r.path))
            .ok_or_else(|| anyhow::anyhow!("{} has no branch to start from", r.path))?;
        let root = self.worktree_root(p);
        let (path, _) = new_worktree(
            &r.path,
            &branch_name(prompt),
            &base,
            &root.to_string_lossy(),
        )?;
        self.store.set(&format!("setup:{path}"), "1");
        Ok(path)
    }

    /// Every worktree saturnd made, in every project on this machine.
    pub fn worktrees(&self) -> Worktrees {
        let cfg = self.config().worktrees;
        let sessions = self.store.all_sessions();
        let mut list = Vec::new();
        for p in self.store.projects() {
            let root = self.worktree_root(&p);
            for r in p.repos.iter().filter(|r| is_repo(&r.path)) {
                let base = default_branch(&r.path);
                for w in worktrees(&r.path)
                    .into_iter()
                    .filter(|w| Path::new(&w.path).starts_with(&root))
                {
                    let mine: Vec<&Session> =
                        sessions.iter().filter(|s| inside(s, &w.path)).collect();
                    let merged = match (&w.branch, &base) {
                        (Some(b), Some(base)) => b != base && contained_in(&r.path, b, base),
                        _ => false,
                    };
                    list.push(WorktreeInfo {
                        project_id: p.id.clone(),
                        repo: r.name.clone(),
                        sessions: mine.iter().filter(|s| !s.archived).count() as u32,
                        dirty: is_dirty(&w.path),
                        merged,
                        last_activity: mine
                            .iter()
                            .map(|s| s.last_activity)
                            .max()
                            .unwrap_or_else(|| modified(&w.path)),
                        path: w.path,
                        branch: w.branch,
                    });
                }
            }
        }
        list.sort_by_key(|w| std::cmp::Reverse(w.last_activity));
        Worktrees {
            cleanup: cfg.cleanup,
            idle_days: cfg.idle_days,
            list,
        }
    }

    /// Removes the worktrees nothing needs: no session in them is open, nothing is uncommitted, and the branch is
    /// merged or the folder has been idle for `idle_days`. The branch goes too only when it holds nothing of its own.
    /// `manual` runs the rules even with the automatic cleanup turned off.
    pub fn clean_worktrees(&self, manual: bool) -> Vec<String> {
        let all = self.worktrees();
        if !all.cleanup && !manual {
            return vec![];
        }
        self.store.set(LAST_CLEAN, &now().to_string());
        let idle = (all.idle_days > 0).then(|| now() - all.idle_days as i64 * DAY_MS);
        let mut removed = Vec::new();
        for w in all.list {
            if w.sessions > 0 || w.dirty {
                continue;
            }
            if !w.merged && idle.is_none_or(|t| w.last_activity > t) {
                continue;
            }
            let Some(repo) = self
                .store
                .project(&w.project_id)
                .and_then(|p| self.repo_path(&p, Some(&w.repo)).ok())
            else {
                continue;
            };
            match remove_worktree(&repo.path, &w.path, w.branch.as_deref(), w.merged) {
                Ok(()) => removed.push(w.path),
                Err(e) => eprintln!("saturnd: could not remove worktree {}: {e}", w.path),
            }
        }
        for p in self.store.projects() {
            for r in p.repos.iter().filter(|r| is_repo(&r.path)) {
                let _ = try_git(&r.path, &["worktree", "prune"]);
            }
        }
        removed
    }

    /// Runs the cleanup from the schedule, at most once an hour.
    pub fn clean_worktrees_when_due(&self) {
        let last = self
            .store
            .get(LAST_CLEAN)
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        if now() - last >= CLEAN_EVERY_MS {
            self.clean_worktrees(false);
        }
    }

    /// Puts back the worktree the cleanup removed under an archived session, so it opens where it was.
    /// Says whether it did, since the folder then needs the repo's setup again.
    pub fn restore_session_worktree(&self, s: &Session) -> R<bool> {
        if exists(&s.cwd) {
            return Ok(false);
        }
        let (Some(branch), Some(p)) = (s.branch.as_deref(), self.store.project(&s.project_id))
        else {
            return Ok(false);
        };
        if !Path::new(&s.cwd).starts_with(self.worktree_root(&p)) {
            return Ok(false);
        }
        let r = self.repo_path(&p, Some(&s.repo))?;
        let base = default_branch(&r.path)
            .ok_or_else(|| anyhow::anyhow!("{} has no branch to start from", r.path))?;
        restore_worktree(&r.path, &s.cwd, branch, &base)?;
        self.store.set(&format!("setup:{}", s.cwd), "1");
        Ok(true)
    }
}

impl Core {
    /// A terminal reopened in a worktree that was just put back runs the repo's setup before its command.
    pub fn with_pending_setup(&self, s: &Session) -> Session {
        let key = format!("setup:{}", s.cwd);
        if self.store.get(&key).is_none_or(|v| v.is_empty()) {
            return s.clone();
        }
        self.store.del(&key);
        let steps = saturn_repo::repo_config::load_repo_config(&s.cwd).setup;
        if steps.is_empty() {
            return s.clone();
        }
        Session {
            command: vec![
                self.config().shell,
                "-lc".into(),
                format!(
                    "({}) || echo \"saturn: setup failed\"; exec {}",
                    steps.join(" && "),
                    saturn_base::argv::display(&s.command)
                ),
            ],
            ..s.clone()
        }
    }
}
