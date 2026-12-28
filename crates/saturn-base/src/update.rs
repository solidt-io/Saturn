//! Updating an installed Saturn: which build runs, what a channel points at, and installing another one
//! from a checkout Saturn keeps for itself in `<data>/src`, with the repo's own scripts/install.sh.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::config::{str_of, sub_table, table, update_config};
use crate::git::{git, try_git};
use crate::paths::Paths;
use crate::protocol::{Build, Change, UpdateJob, UpdateJobState};

pub const DEFAULT_REPO: &str = "https://github.com/solidt-io/Saturn.git";
const LATEST: &str = "refs/saturn/latest";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Channel {
    /// The newest vMAJOR.MINOR.PATCH tag.
    Stable,
    /// The `nightly` tag, which CI moves to main once main has built.
    Nightly,
    Main,
    Branch(String),
    Pr(u32),
}

impl Channel {
    /// "stable", "nightly", "main", "pr:12", "branch:foo", or a bare branch name.
    pub fn parse(s: &str) -> anyhow::Result<Channel> {
        let s = s.trim();
        Ok(match s {
            "stable" => Channel::Stable,
            "nightly" => Channel::Nightly,
            "main" => Channel::Main,
            "" => anyhow::bail!("No channel given"),
            _ => {
                if let Some(n) = s.strip_prefix("pr:").or_else(|| s.strip_prefix('#')) {
                    Channel::Pr(
                        n.parse()
                            .map_err(|_| anyhow::anyhow!("Not a PR number: {n}"))?,
                    )
                } else {
                    let b = s.strip_prefix("branch:").unwrap_or(s);
                    if b.is_empty() || b.starts_with('-') || b.contains("..") || b.contains(' ') {
                        anyhow::bail!("Not a branch name: {b}");
                    }
                    Channel::Branch(b.into())
                }
            }
        })
    }

    pub fn key(&self) -> String {
        match self {
            Channel::Stable => "stable".into(),
            Channel::Nightly => "nightly".into(),
            Channel::Main => "main".into(),
            Channel::Pr(n) => format!("pr:{n}"),
            Channel::Branch(b) => format!("branch:{b}"),
        }
    }

    /// What to fetch into refs/saturn/latest; Stable fetches all v* tags instead.
    fn refspec(&self) -> Option<String> {
        match self {
            Channel::Stable => None,
            Channel::Nightly => Some("refs/tags/nightly".into()),
            Channel::Main => Some("refs/heads/main".into()),
            Channel::Branch(b) => Some(format!("refs/heads/{b}")),
            Channel::Pr(n) => Some(format!("refs/pull/{n}/head")),
        }
    }
}

#[derive(Clone, Debug)]
pub struct UpdateConfig {
    pub channel: Channel,
    pub repo: String,
    /// Look up newer versions of the agent CLIs too.
    pub agents: bool,
}

pub fn update_settings(raw: &toml::Table) -> UpdateConfig {
    let t = table(raw, "update");
    UpdateConfig {
        channel: str_of(t, "channel")
            .and_then(|c| Channel::parse(&c).ok())
            .unwrap_or(Channel::Nightly),
        repo: str_of(t, "repo").unwrap_or_else(|| DEFAULT_REPO.into()),
        agents: t.get("agents").and_then(|v| v.as_bool()).unwrap_or(true),
    }
}

pub fn save_channel(paths: &Paths, channel: &Channel) -> anyhow::Result<()> {
    update_config(&paths.config, |raw| {
        sub_table(raw, &["update"]).insert("channel".into(), channel.key().into());
    })?;
    Ok(())
}

/// What scripts/install.sh writes next to the binaries it installs.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct AppJson {
    commit: String,
    time: i64,
    #[serde(default)]
    dirty: bool,
    #[serde(default)]
    r#ref: String,
}

impl From<AppJson> for Build {
    fn from(a: AppJson) -> Build {
        Build {
            commit: a.commit,
            time: Some(a.time),
            dirty: a.dirty,
            channel: Some(a.r#ref).filter(|r| !r.is_empty()),
        }
    }
}

fn read_app_json(file: &Path) -> Option<Build> {
    let raw = std::fs::read_to_string(file).ok()?;
    serde_json::from_str::<AppJson>(&raw).ok().map(Into::into)
}

/// This process runs from `<data>/app/bin`. Nix wraps the binaries, so the one running is `.saturnd-wrapped`
/// next to the `saturnd` the link points at; the folder is what both share.
pub fn runs_from_install(paths: &Paths) -> bool {
    let Some(dir) = std::env::current_exe()
        .and_then(|e| e.canonicalize())
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    else {
        return false;
    };
    paths
        .data
        .join("app/bin")
        .canonicalize()
        .is_ok_and(|d| d == dir)
}

/// The build this process runs: `<data>/app.json`, when it runs from that install.
/// A saturnd started from a checkout with cargo has none.
pub fn running_build(paths: &Paths) -> Option<Build> {
    if !runs_from_install(paths) {
        return None;
    }
    read_app_json(&paths.data.join("app.json"))
}

/// The install `saturn update --rollback` goes back to.
pub fn previous_build(paths: &Paths) -> Option<Build> {
    if !paths.data.join("app.prev").exists() {
        return None;
    }
    read_app_json(&paths.data.join("app.prev.json"))
}

pub fn checkout_dir(paths: &Paths) -> PathBuf {
    paths.data.join("src")
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap_or_default()
}

/// Clones the repo into `<data>/src` the first time and points origin at `repo`.
fn ensure_checkout(paths: &Paths, repo: &str) -> anyhow::Result<PathBuf> {
    let dir = checkout_dir(paths);
    if !dir.join(".git").exists() {
        std::fs::create_dir_all(&paths.data)?;
        git(
            s(&paths.data),
            &["clone", "--quiet", "--no-checkout", repo, s(&dir)],
        )?;
    } else if try_git(s(&dir), &["remote", "get-url", "origin"]).as_deref() != Some(repo) {
        git(s(&dir), &["remote", "set-url", "origin", repo])?;
    }
    Ok(dir)
}

/// The newest v<major>.<minor>.<patch> tag of a list.
fn newest_tag(tags: &str) -> Option<String> {
    tags.lines()
        .map(str::trim)
        .filter_map(|t| {
            let version = t.strip_prefix('v')?;
            let digits = version_of(version)?;
            (digits.len() == 3 && !version.contains(['-', '+', ' '])).then_some((t, digits))
        })
        .max_by(|a, b| a.1.cmp(&b.1))
        .map(|(t, _)| t.to_string())
}

/// The numbers of a "1.2.3" version, ignoring anything after them.
pub fn version_of(s: &str) -> Option<Vec<u64>> {
    let core = s.split(['-', '+', ' ']).next()?;
    let parts: Vec<u64> = core
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    (!parts.is_empty()).then_some(parts)
}

pub struct Latest {
    pub commit: String,
    pub time: Option<i64>,
    pub git_ref: String,
}

/// Fetches what the channel points at into the checkout, without changing the files in it.
pub fn fetch_latest(paths: &Paths, repo: &str, channel: &Channel) -> anyhow::Result<Latest> {
    let dir = ensure_checkout(paths, repo)?;
    let d = s(&dir);
    let git_ref = match channel.refspec() {
        Some(r) => r,
        None => {
            git(
                d,
                &[
                    "fetch",
                    "--quiet",
                    "--force",
                    "--prune",
                    "origin",
                    "+refs/tags/v*:refs/tags/v*",
                ],
            )?;
            let tag = newest_tag(&git(d, &["tag", "--list", "v*"])?)
                .ok_or_else(|| anyhow::anyhow!("The repo has no v* release tags yet"))?;
            format!("refs/tags/{tag}")
        }
    };
    let fetched = git(
        d,
        &[
            "fetch",
            "--quiet",
            "--force",
            "--no-tags",
            "origin",
            &format!("+{git_ref}:{LATEST}"),
        ],
    );
    if let Err(e) = fetched {
        let msg = e.to_string();
        if msg.contains("couldn't find remote ref") {
            anyhow::bail!("{} has no {git_ref}", repo);
        }
        return Err(e);
    }
    let commit = git(d, &["rev-parse", &format!("{LATEST}^{{commit}}")])?;
    let time = try_git(d, &["log", "-1", "--format=%ct", &commit]).and_then(|t| t.parse().ok());
    Ok(Latest {
        commit,
        time,
        git_ref,
    })
}

/// The commits in `latest` that `current` lacks, newest first; empty when the checkout doesn't know `current`.
pub fn changes(paths: &Paths, current: &str, latest: &str, max: usize) -> Vec<Change> {
    let dir = checkout_dir(paths);
    let range = format!("{current}..{latest}");
    let n = format!("--max-count={max}");
    let Some(out) = try_git(
        s(&dir),
        &["log", "--no-merges", &n, "--format=%H%x09%ct%x09%s", &range],
    ) else {
        return vec![];
    };
    out.lines()
        .filter_map(|l| {
            let mut it = l.splitn(3, '\t');
            Some(Change {
                commit: it.next()?.into(),
                time: it.next()?.parse().ok()?,
                subject: it.next()?.into(),
            })
        })
        .collect()
}

pub fn job_file(paths: &Paths) -> PathBuf {
    paths.state.join("update.json")
}

pub fn log_file(paths: &Paths) -> PathBuf {
    paths.state.join("update.log")
}

pub fn read_job(paths: &Paths) -> Option<UpdateJob> {
    serde_json::from_str(&std::fs::read_to_string(job_file(paths)).ok()?).ok()
}

fn write_job(paths: &Paths, job: &UpdateJob) -> anyhow::Result<()> {
    std::fs::create_dir_all(&paths.state)?;
    let tmp = paths.state.join("update.json.tmp");
    std::fs::write(&tmp, serde_json::to_string(job)?)?;
    std::fs::rename(tmp, job_file(paths))?;
    Ok(())
}

/// The last lines of the update log.
pub fn log_tail(paths: &Paths, lines: usize) -> Vec<String> {
    let raw = std::fs::read_to_string(log_file(paths)).unwrap_or_default();
    let all: Vec<&str> = raw.lines().collect();
    all[all.len().saturating_sub(lines)..]
        .iter()
        .map(|l| l.to_string())
        .collect()
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn log(file: &mut File, line: &str) {
    let _ = writeln!(file, "{line}");
}

fn run_logged(cmd: &mut Command, file: &File) -> anyhow::Result<()> {
    let status = cmd
        .stdin(Stdio::null())
        .stdout(file.try_clone()?)
        .stderr(file.try_clone()?)
        .status()?;
    if !status.success() {
        anyhow::bail!("{:?} failed with {status}", cmd.get_program());
    }
    Ok(())
}

/// Restarts saturnd when systemd runs it from this install; one from another install, or a test's, is left alone.
/// Terminals and chats come back after the restart.
fn restart_daemon(paths: &Paths, file: &File) -> anyhow::Result<bool> {
    let systemctl = |args: &[&str]| Command::new("systemctl").arg("--user").args(args).output();
    let ours = paths.data.join("app/bin/saturnd");
    let unit = systemctl(&["show", "--property=ExecStart", "--value", "saturnd"])
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    if !unit.contains(s(&ours)) {
        return Ok(false);
    }
    if !systemctl(&["is-active", "--quiet", "saturnd"]).is_ok_and(|o| o.status.success()) {
        return Ok(false);
    }
    run_logged(
        Command::new("systemctl").args(["--user", "restart", "saturnd"]),
        file,
    )?;
    Ok(true)
}

fn finish(
    paths: &Paths,
    mut job: UpdateJob,
    res: anyhow::Result<bool>,
    file: &mut File,
) -> anyhow::Result<()> {
    job.finished = Some(now());
    match res {
        Ok(restarted) => {
            job.state = UpdateJobState::Installed;
            job.restarted = restarted;
            log(
                file,
                if restarted {
                    "Installed; saturnd restarted."
                } else {
                    "Installed; restart saturnd to switch."
                },
            );
            write_job(paths, &job)?;
            Ok(())
        }
        Err(e) => {
            log(file, &format!("Update failed: {e:#}"));
            job.state = UpdateJobState::Failed;
            job.error = Some(format!("{e:#}"));
            write_job(paths, &job)?;
            Err(e)
        }
    }
}

fn start_job(
    paths: &Paths,
    channel: Option<&Channel>,
    rollback: bool,
) -> anyhow::Result<(UpdateJob, File)> {
    std::fs::create_dir_all(&paths.state)?;
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(log_file(paths))?;
    let job = UpdateJob {
        state: UpdateJobState::Running,
        channel: channel.map(Channel::key),
        commit: None,
        rollback,
        started: now(),
        finished: None,
        restarted: false,
        error: None,
    };
    write_job(paths, &job)?;
    Ok((job, file))
}

/// Checks out what the channel points at, runs its scripts/install.sh and restarts saturnd.
/// Runs outside saturnd, as `saturn update --apply`, so the restart doesn't end it.
pub fn apply(paths: &Paths, repo: &str, channel: &Channel) -> anyhow::Result<()> {
    let (mut job, mut file) = start_job(paths, Some(channel), false)?;
    log(
        &mut file,
        &format!("Updating Saturn to {} from {repo}", channel.key()),
    );
    let res = (|| {
        let latest = fetch_latest(paths, repo, channel)?;
        job.commit = Some(latest.commit.clone());
        write_job(paths, &job)?;
        log(
            &mut file,
            &format!("{} is {}", latest.git_ref, latest.commit),
        );
        let dir = checkout_dir(paths);
        git(
            s(&dir),
            &["checkout", "--quiet", "--force", "--detach", &latest.commit],
        )?;
        git(s(&dir), &["clean", "--quiet", "-fd"])?;
        run_logged(
            Command::new(dir.join("scripts/install.sh"))
                .current_dir(&dir)
                .env("SATURN_UPDATE_REF", channel.key()),
            &file,
        )?;
        restart_daemon(paths, &file)
    })();
    finish(paths, job, res, &mut file)
}

/// Swaps the install with the one before it, and restarts saturnd.
pub fn rollback(paths: &Paths) -> anyhow::Result<()> {
    let (job, mut file) = start_job(paths, None, true)?;
    let res = (|| {
        let d = &paths.data;
        if !d.join("app.prev").exists() {
            anyhow::bail!("There is no earlier install to go back to");
        }
        log(&mut file, "Going back to the previous install");
        for name in ["app", "ui", "app.json"] {
            swap(&d.join(name), &d.join(prev_name(name)))?;
        }
        restart_daemon(paths, &file)
    })();
    finish(paths, job, res, &mut file)
}

fn prev_name(name: &str) -> String {
    match name.strip_suffix(".json") {
        Some(stem) => format!("{stem}.prev.json"),
        None => format!("{name}.prev"),
    }
}

/// Swaps two paths by renaming. On NixOS both are garbage-collection roots by name, so each keeps its store path alive.
fn swap(a: &Path, b: &Path) -> anyhow::Result<()> {
    let tmp = a.with_extension("swap");
    let (ea, eb) = (a.symlink_metadata().is_ok(), b.symlink_metadata().is_ok());
    if ea {
        std::fs::rename(a, &tmp)?;
    }
    if eb {
        std::fs::rename(b, a)?;
    }
    if ea {
        std::fs::rename(&tmp, b)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_parse_and_round_trip() {
        for (s, c) in [
            ("nightly", Channel::Nightly),
            ("stable", Channel::Stable),
            ("main", Channel::Main),
            ("pr:12", Channel::Pr(12)),
            ("#12", Channel::Pr(12)),
            ("branch:fix/login", Channel::Branch("fix/login".into())),
            ("fix/login", Channel::Branch("fix/login".into())),
        ] {
            let got = Channel::parse(s).unwrap();
            assert_eq!(got, c, "{s}");
            assert_eq!(Channel::parse(&got.key()).unwrap(), c);
        }
        assert!(Channel::parse("pr:x").is_err());
        assert!(Channel::parse("--upload-pack=x").is_err());
        assert!(Channel::parse("a..b").is_err());
    }

    #[test]
    fn picks_the_newest_release_tag() {
        assert_eq!(
            newest_tag("v0.9.0\nv0.10.0\nv0.2.1\nnightly\nvx").as_deref(),
            Some("v0.10.0")
        );
        assert_eq!(newest_tag("nightly"), None);
        assert_eq!(
            newest_tag("v2.0.0-nightly.1\nv1.0.0\nv2.0.0-rc.3\nv99").as_deref(),
            Some("v1.0.0")
        );
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(version_of("2.1.333").unwrap() > version_of("2.1.40").unwrap());
        assert_eq!(version_of("1.7.0-beta.1"), Some(vec![1, 7, 0]));
        assert_eq!(version_of("x"), None);
    }

    #[test]
    fn swaps_and_swaps_back() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("app"), t.path().join("app.prev"));
        std::fs::write(&a, "new").unwrap();
        std::fs::write(&b, "old").unwrap();
        swap(&a, &b).unwrap();
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "new");
        assert_eq!(prev_name("app.json"), "app.prev.json");
        assert_eq!(prev_name("ui"), "ui.prev");
    }

    #[test]
    fn reads_the_build_install_sh_wrote() {
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("app.json");
        std::fs::write(
            &f,
            r#"{"commit":"abc","time":5,"dirty":false,"ref":"nightly"}"#,
        )
        .unwrap();
        let b = read_app_json(&f).unwrap();
        assert_eq!(
            (b.commit.as_str(), b.time, b.channel.as_deref()),
            ("abc", Some(5), Some("nightly"))
        );
    }
}
