//! The worktrees saturnd makes for sessions: a fresh one per session, the cleanup that removes them once nothing
//! needs them, and bringing one back when its archived session is opened again.

use std::collections::HashMap;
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

// Evaluate eligibility on the owning daemon. The client's wall clock may
// differ, especially after either machine wakes from sleep.
fn eligible(mut snapshot: Worktrees, at: i64) -> Worktrees {
    let idle = (snapshot.idle_days > 0).then(|| at - snapshot.idle_days as i64 * DAY_MS);
    snapshot.list.retain(|w| {
        w.sessions == 0 && !w.dirty && (w.merged || idle.is_some_and(|t| w.last_activity <= t))
    });
    snapshot
}

fn restrict(snapshot: &mut Worktrees, review: &Worktrees) -> R<()> {
    anyhow::ensure!(
        review.cleanup == snapshot.cleanup
            && review.idle_days == snapshot.idle_days
            && !review.list.is_empty()
            && review.list.len() <= snapshot.list.len(),
        "Worktree cleanup changed. Refresh and review again."
    );
    let mut rows: HashMap<_, _> = review.list.iter().map(|row| (&row.path, row)).collect();
    // A worktree may have become eligible since the review. Never add it
    // to the request or trust a client-supplied path for deletion.
    snapshot
        .list
        .retain(|row| rows.remove(&row.path) == Some(row));
    anyhow::ensure!(
        rows.is_empty() && snapshot.list.len() == review.list.len(),
        "A reviewed worktree changed. Refresh and review again."
    );
    Ok(())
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

    pub(crate) fn worktrees_snapshot(&self, review: bool) -> R<serde_json::Value> {
        let all = self.worktrees();
        let mut data = serde_json::to_value(&all)?;
        if review {
            data["review"] = serde_json::to_value(eligible(all, now()))?;
        }
        Ok(data)
    }

    /// Removes the worktrees nothing needs: no session in them is open, nothing is uncommitted, and the branch is
    /// merged or the folder has been idle for `idle_days`. The branch goes too only when it holds nothing of its own.
    /// `manual` runs the rules even with the automatic cleanup turned off.
    pub fn clean_worktrees(&self, manual: bool) -> Vec<String> {
        self.clean_checked(manual, None).unwrap_or_default()
    }

    pub(crate) fn clean_checked(&self, manual: bool, review: Option<Worktrees>) -> R<Vec<String>> {
        let mut all = eligible(self.worktrees(), now());
        if !all.cleanup && !manual {
            return Ok(vec![]);
        }
        if let Some(review) = &review {
            restrict(&mut all, review)?;
        } else {
            self.store.set(LAST_CLEAN, &now().to_string());
        }
        let mut removed = Vec::new();
        for w in all.list {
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
        if review.is_none() {
            for p in self.store.projects() {
                for r in p.repos.iter().filter(|r| is_repo(&r.path)) {
                    let _ = try_git(&r.path, &["worktree", "prune"]);
                }
            }
        }
        Ok(removed)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(path: &str) -> WorktreeInfo {
        WorktreeInfo {
            project_id: "project".into(),
            repo: "repo".into(),
            path: path.into(),
            branch: Some(path.into()),
            dirty: false,
            sessions: 0,
            merged: true,
            last_activity: DAY_MS,
        }
    }

    #[test]
    fn idle_age_is_inclusive_is_disabled_by_zero_and_never_overrides_dirty_or_active() {
        let mut idle = tree("idle");
        idle.merged = false;
        let mut dirty = tree("dirty");
        dirty.dirty = true;
        let mut active = tree("active");
        active.sessions = 1;
        let mut all = Worktrees {
            cleanup: false,
            idle_days: 1,
            list: vec![tree("merged"), dirty, active, idle.clone()],
        };
        assert_eq!(
            eligible(all.clone(), 2 * DAY_MS).list,
            vec![tree("merged"), idle]
        );
        assert_eq!(
            eligible(all.clone(), 2 * DAY_MS - 1).list,
            vec![tree("merged")]
        );
        all.idle_days = 0;
        assert_eq!(eligible(all, 30 * DAY_MS).list, vec![tree("merged")]);
    }

    #[test]
    fn a_review_never_adds_later_candidates_and_rejects_stale_or_duplicate_ones() {
        let initial = Worktrees {
            cleanup: false,
            idle_days: 2,
            list: vec![tree("a"), tree("b")],
        };
        let mut all = initial.clone();
        all.list.push(tree("late"));
        let mut actual = all.clone();
        restrict(&mut actual, &initial).unwrap();
        assert_eq!(actual, initial);
        let mut duplicate = Worktrees {
            list: vec![tree("a"), tree("a")],
            ..initial.clone()
        };
        assert!(restrict(&mut duplicate, &initial).is_err());
        for stale in [
            Worktrees {
                idle_days: 1,
                ..initial.clone()
            },
            Worktrees {
                cleanup: true,
                ..initial.clone()
            },
            Worktrees {
                list: vec![tree("b"), tree("b")],
                ..initial.clone()
            },
            Worktrees {
                list: vec![WorktreeInfo {
                    merged: false,
                    ..tree("a")
                }],
                ..initial.clone()
            },
            Worktrees {
                list: vec![WorktreeInfo {
                    project_id: "new".into(),
                    ..tree("a")
                }],
                ..initial.clone()
            },
        ] {
            assert!(restrict(&mut all.clone(), &stale).is_err());
        }
    }
}
