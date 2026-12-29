//! Reviewed updates are additive. Older clients omit `expected` and continue
//! to leave an existing origin alone when sending `remote: null`.
use super::{R, WikiSetup, WikiStatus};
use anyhow::{Context, ensure};
use saturn_base::git::{git, remote_url};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempPath;

pub(super) static SETTINGS: std::sync::Mutex<()> = std::sync::Mutex::new(());
const STALE: &str = "The wiki settings changed. Reload them and review your changes.";

fn same_settings(a: &WikiStatus, b: &WikiStatus) -> bool {
    a.path == b.path
        && a.exists == b.exists
        && a.remote == b.remote
        && a.sync.at == b.sync.at
        && a.maintainer.run == b.maintainer.run
        && a.maintainer.at == b.maintainer.at
        && a.maintainer.pr_auto == b.maintainer.pr_auto
        && a.maintainer.model == b.maintainer.model
}

pub(super) fn prepare(
    input: &WikiSetup,
    root: &str,
    current: impl FnOnce() -> WikiStatus,
) -> R<Option<RemoteEdit>> {
    let next = input
        .remote
        .as_ref()
        .and_then(Option::as_deref)
        .filter(|s| !s.is_empty());
    let Some(expected) = &input.expected else {
        ensure!(
            !input.remove_remote,
            "Review the current wiki settings before removing the origin."
        );
        saturn_tools::wiki::init_wiki(root, next)?;
        return Ok(None);
    };
    ensure!(same_settings(expected, &current()), STALE);
    let same_path = expected.path.as_deref() == Some(root);
    let old = if same_path {
        expected.remote.as_deref()
    } else {
        None
    };
    if input.remove_remote {
        ensure!(
            old.is_some() && same_path && input.remote == Some(None),
            "Only the reviewed origin of the current wiki can be removed."
        );
    } else if let Some(url) = next {
        ensure!(
            !url.starts_with('-') && !url.chars().any(char::is_control),
            "Invalid wiki origin."
        );
    }
    saturn_tools::wiki::init_wiki(root, None)?;
    if !input.remove_remote && (next.is_none() || next == old) {
        return Ok(None);
    }
    RemoteEdit::prepare(root, old, next).map(Some)
}

/// Use Git's own config.lock protocol and edit a copy via Git's config parser.
/// Removing an origin detaches it from the wiki without deleting local branches,
/// commits, tracking refs, or another remote. Never edit an enclosing repository.
pub(super) struct RemoteEdit {
    lock: TempPath,
    config: PathBuf,
}

impl RemoteEdit {
    fn prepare(root: &str, old: Option<&str>, next: Option<&str>) -> R<Self> {
        let cwd = Path::new(root);
        let top = git(root, &["rev-parse", "--show-toplevel"])?;
        ensure!(
            cwd.canonicalize()? == fs::canonicalize(top)?,
            "The wiki must have its own repository to change its origin."
        );
        let common = cwd.join(git(root, &["rev-parse", "--git-common-dir"])?);
        let config = common.join("config");
        ensure!(
            fs::symlink_metadata(&config)?.is_file(),
            "The Git config must be a regular file."
        );
        let path = common.join("config.lock");
        // Start private even when the process has a permissive umask.
        drop(
            tempfile::NamedTempFile::new_in(&common)?
                .persist_noclobber(&path)
                .context("Git is updating the wiki. Try again when it has finished.")?,
        );
        let lock = TempPath::try_from_path(path)?;
        fs::copy(&config, &lock)?;
        let file = lock.to_str().context("Unsupported Git config path.")?;
        let edit = |args: &[&str]| {
            let mut fields = vec!["config", "--file", file];
            fields.extend_from_slice(args);
            git(root, &fields).map_err(|_| anyhow::anyhow!("Could not update the wiki Git config."))
        };
        // Refuse to remove more than was reviewed, including private push URLs,
        // aliases and multi-URL remotes. A reader cannot supply these by omission.
        ensure!(remote_url(root, "origin").as_deref() == old, STALE);
        if let Some(expected) = old {
            ensure!(
                edit(&["--get-all", "remote.origin.url"])? == expected,
                STALE
            );
            ensure!(
                git(root, &["remote", "get-url", "--all", "origin"])? == expected
                    && git(root, &["remote", "get-url", "--push", "--all", "origin"])? == expected,
                STALE
            );
            let fields = edit(&["--name-only", "--get-regexp", r"^remote\.origin\."])?;
            ensure!(
                fields
                    .lines()
                    .all(|key| matches!(key, "remote.origin.url" | "remote.origin.fetch")),
                "This origin has custom Git settings. Update it with Git."
            );
        }
        match next {
            Some(url) => {
                edit(&["remote.origin.url", url])?;
                if old.is_none() {
                    edit(&["remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"])?;
                }
            }
            None => {
                edit(&["--remove-section", "remote.origin"])?;
            }
        }
        Ok(Self { lock, config })
    }

    pub(super) fn apply(self) -> R<()> {
        self.lock.persist(self.config)?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn status(root: &str) -> WikiStatus {
        serde_json::from_value(json!({
            "path": root, "exists":true,"isGit":true,"remote":remote_url(root,"origin"),
            "maintainer":{}, "sync":{}
        }))
        .unwrap()
    }
    fn review(root: &str, expected: &WikiStatus, next: Option<&str>) -> R<Option<RemoteEdit>> {
        let update = serde_json::from_value(json!({
            "path": root, "expected": expected, "remote": next,"removeRemote":next.is_none()
        }))?;
        prepare(&update, root, || status(root))
    }

    #[test]
    fn old_null_preserves_origin_and_new_removal_is_conditional() -> R<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().to_str().unwrap();
        saturn_tools::wiki::init_wiki(root, Some("old.git"))?;
        git(root, &["remote", "add", "upstream", "other.git"])?;
        for p in [json!({"path":root}), json!({"path":root,"remote":null})] {
            let update = serde_json::from_value(p)?;
            assert!(prepare(&update, root, || unreachable!())?.is_none());
        }
        let base = status(root);
        assert_eq!(base.remote.as_deref(), Some("old.git"));
        let pending = review(root, &base, None)?.unwrap();
        assert_eq!(status(root).remote, base.remote);
        assert!(git(root, &["remote", "set-url", "origin", "competing.git"]).is_err());
        drop(pending);
        assert_eq!(status(root).remote, base.remote);
        git(root, &["remote", "set-url", "origin", "competing.git"])?;
        assert!(review(root, &base, None).is_err());
        let next = status(root);
        assert_eq!(next.remote.as_deref(), Some("competing.git"));
        review(root, &next, None)?.unwrap().apply()?;
        assert_eq!(remote_url(root, "origin"), None);
        assert_eq!(remote_url(root, "upstream").as_deref(), Some("other.git"));
        review(root, &status(root), Some("new.git"))?
            .unwrap()
            .apply()?;
        assert_eq!(remote_url(root, "origin").as_deref(), Some("new.git"));
        assert!(!temp.path().join(".git/config.lock").exists());
        Ok(())
    }

    #[test]
    fn refuses_unreviewed_settings_urls_other_repositories_and_locks() -> R<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().to_str().unwrap();
        saturn_tools::wiki::init_wiki(root, Some("existing.git"))?;
        let mut stale = status(root);
        stale.maintainer.pr_auto = true;
        assert!(review(root, &stale, None).is_err());
        let base = status(root);
        let unreviewed =
            serde_json::from_value(json!({"path":root,"removeRemote":true,"remote":null}))?;
        assert!(prepare(&unreviewed, root, || status(root)).is_err());
        let lock = temp.path().join(".git/config.lock");
        fs::write(&lock, b"in use")?;
        assert!(review(root, &base, None).is_err());
        assert_eq!(fs::read(&lock)?, b"in use");
        fs::remove_file(lock)?;
        let nested = temp.path().join("nested");
        fs::create_dir(&nested)?;
        let child = nested.to_str().unwrap();
        assert!(review(child, &status(child), None).is_err());
        git(
            root,
            &["remote", "set-url", "--push", "origin", "private.git"],
        )?;
        assert!(review(root, &base, None).is_err());
        assert_eq!(status(root).remote, base.remote);
        Ok(())
    }
}
