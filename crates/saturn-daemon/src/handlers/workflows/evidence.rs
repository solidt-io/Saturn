//! Bound patch capture at the pipe. A large repository must not cause an
//! unbounded allocation or produce a misleading, silently truncated review.
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::process::Stdio;
use std::time::Duration;
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

const MAX_PATCH: usize = 2 * 1024 * 1024;
const MAX_EXTRA_FILES: usize = 256;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Evidence {
    pub base: String,
    pub head: String,
    pub digest: String,
    pub patch: String,
}

async fn git(cwd: &str, args: &[&str], max: usize, diff: bool) -> Result<Vec<u8>> {
    let mut child = Command::new("git")
        .current_dir(cwd)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("No git output"))?;
    let mut out = Vec::new();
    stdout.take((max + 1) as u64).read_to_end(&mut out).await?;
    ensure!(out.len() <= max, "Workflow patch exceeds 2 MiB");
    let status = child.wait().await?;
    ensure!(
        status.success() || (diff && status.code() == Some(1)),
        "Cannot capture workflow patch"
    );
    Ok(out)
}

async fn read_checkout(cwd: &str, base: &str) -> Result<Evidence> {
    let head = String::from_utf8(
        git(cwd, &["rev-parse", "--verify", "HEAD^{commit}"], 128, false).await?,
    )?
    .trim()
    .to_owned();
    let mut bytes = git(
        cwd,
        &[
            "diff",
            "--binary",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            base,
            "--",
        ],
        MAX_PATCH,
        false,
    )
    .await?;
    let files = git(
        cwd,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        65536,
        false,
    )
    .await?;
    for (count, path) in files
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .enumerate()
    {
        ensure!(
            count < MAX_EXTRA_FILES,
            "Too many untracked files for an exact patch"
        );
        let file = std::str::from_utf8(path)?;
        let metadata = std::fs::symlink_metadata(std::path::Path::new(cwd).join(file))?;
        ensure!(
            metadata.is_file() || metadata.is_symlink(),
            "Cannot capture special files in a workflow patch"
        );
        bytes.extend(
            git(
                cwd,
                &[
                    "diff",
                    "--binary",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-index",
                    "--",
                    "/dev/null",
                    file,
                ],
                MAX_PATCH - bytes.len(),
                true,
            )
            .await?,
        );
    }
    let digest = format!("{:x}", Sha256::digest(&bytes));
    Ok(Evidence {
        base: base.into(),
        head,
        digest,
        patch: String::from_utf8(bytes)
            .map_err(|_| anyhow::anyhow!("The workflow patch needs UTF-8 text or binary diffs"))?,
    })
}

pub(super) async fn capture(cwd: &str, base: &str) -> Result<Evidence> {
    match timeout(Duration::from_secs(10), read_checkout(cwd, base)).await {
        Ok(result) => result,
        Err(_) => bail!("Timed out capturing the workflow patch"),
    }
}

impl Evidence {
    pub fn verify(&self, current: &Evidence) -> Result<()> {
        ensure!(
            self.base == current.base && self.head == current.head && self.digest == current.digest,
            "The checkout changed since the previous step. Review and test a fresh patch"
        );
        Ok(())
    }
}

/// Restore a captured change only in a freshly allocated worktree. Git rejects
/// absolute paths and paths outside the checkout. Never use --unsafe-paths.
pub(super) async fn apply(cwd: &str, original: &Evidence) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    if original.patch.is_empty() {
        return Ok(());
    }
    let mut child = Command::new("git")
        .current_dir(cwd)
        .args(["apply", "--binary", "--whitespace=nowarn", "-"])
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .stdout(Stdio::null())
        .spawn()?;
    timeout(Duration::from_secs(10), async {
        let mut input = child
            .stdin
            .take()
            .ok_or_else(|| anyhow::anyhow!("No git input"))?;
        input.write_all(original.patch.as_bytes()).await?;
        drop(input);
        ensure!(
            child.wait().await?.success(),
            "Cannot restore the captured patch in the isolated checkout"
        );
        Ok::<(), anyhow::Error>(())
    })
    .await??;
    original.verify(&capture(cwd, &original.base).await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use saturn_base::git::git as run;
    use std::fs;

    #[tokio::test]
    async fn stale_untracked_edits_do_not_inherit_results() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().to_str().unwrap();
        run(path, &["init", "-q"])?;
        fs::write(dir.path().join("tracked"), "old\n")?;
        run(path, &["add", "tracked"])?;
        run(
            path,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-m",
                "init",
            ],
        )?;
        let base = run(path, &["rev-parse", "HEAD"])?;
        fs::write(dir.path().join("tracked"), "new\n")?;
        fs::write(dir.path().join("-other"), "unstaged\n")?;
        let first = capture(path, &base).await?;
        assert!(first.patch.contains("+new") && first.patch.contains("+unstaged"));
        first.verify(&capture(path, &base).await?)?;
        fs::write(dir.path().join("-other"), "different\n")?;
        assert!(first.verify(&capture(path, &base).await?).is_err());
        Ok(())
    }
}
