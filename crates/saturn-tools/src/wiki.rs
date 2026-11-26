use std::path::Path;
use std::sync::LazyLock;

use chrono::{DateTime, Local, NaiveDateTime, NaiveTime, TimeDelta, TimeZone};
use regex::Regex;
use saturn_base::git::{git, is_repo, remote_url, try_git};

pub fn init_wiki(path: &str, remote: Option<&str>) -> anyhow::Result<()> {
    std::fs::create_dir_all(path)?;
    if !is_repo(path) {
        git(path, &["init", "-q", "-b", "main"])?;
    }
    let index = Path::new(path).join("index.md");
    if !index.exists() {
        std::fs::write(
            &index,
            "# Wiki\n\nPlain markdown notes shared by you and your agents. Each project can have its own folder here.\n",
        )?;
    }
    if let Some(remote) = remote.filter(|r| !r.is_empty()) {
        if remote_url(path, "origin").is_some() {
            git(path, &["remote", "set-url", "origin", remote])?;
        } else {
            git(path, &["remote", "add", "origin", remote])?;
        }
    }
    Ok(())
}

/// Commits everything, then pulls and pushes when the wiki has a remote. Returns what it did, e.g. "committed, pushed".
pub fn sync_wiki(path: &str, message: &str) -> anyhow::Result<String> {
    if !is_repo(path) {
        return Ok("not a git repo".into());
    }
    git(path, &["add", "-A"])?;
    let dirty = try_git(path, &["diff", "--cached", "--quiet"]).is_none();
    let mut steps: Vec<&str> = Vec::new();
    if dirty {
        git(
            path,
            &[
                "-c",
                "user.name=Saturn",
                "-c",
                "user.email=saturn@localhost",
                "commit",
                "-q",
                "--no-verify",
                "-m",
                message,
            ],
        )?;
        steps.push("committed");
    } else {
        steps.push("nothing to commit");
    }
    if remote_url(path, "origin").is_some() {
        let branch =
            try_git(path, &["symbolic-ref", "--short", "HEAD"]).unwrap_or_else(|| "main".into());
        let has_upstream = try_git(
            path,
            &["ls-remote", "--exit-code", "--heads", "origin", &branch],
        )
        .is_some();
        if has_upstream {
            git(
                path,
                &["pull", "-q", "--rebase", "--autostash", "origin", &branch],
            )?;
            steps.push("pulled");
        }
        git(path, &["push", "-q", "-u", "origin", &branch])?;
        steps.push("pushed");
    }
    Ok(steps.join(", "))
}

static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{1,2}):(\d{2})$").unwrap());

fn local_ms(n: NaiveDateTime) -> i64 {
    // In a DST gap the wall time does not exist; like Date#setHours, move past the gap.
    Local
        .from_local_datetime(&n)
        .earliest()
        .or_else(|| {
            Local
                .from_local_datetime(&(n + TimeDelta::hours(1)))
                .earliest()
        })
        .map_or_else(|| n.and_utc().timestamp_millis(), |d| d.timestamp_millis())
}

/// True when the daily slot `at` ("HH:MM", local time) has passed since `last_run` (ms), and the slot was less than
/// 12 hours ago, so a machine that was asleep catches up but does not run a day late.
pub fn due_at(at: Option<&str>, last_run: Option<i64>, now: DateTime<Local>) -> bool {
    let Some(m) = at.and_then(|a| SLOT.captures(a.trim())) else {
        return false;
    };
    let (Ok(h), Ok(min)) = (m[1].parse::<i64>(), m[2].parse::<i64>()) else {
        return false;
    };
    // Hours past 23 or minutes past 59 roll over like Date#setHours does.
    let mut slot =
        now.date_naive().and_time(NaiveTime::MIN) + TimeDelta::hours(h) + TimeDelta::minutes(min);
    let now_ms = now.timestamp_millis();
    let mut t = local_ms(slot);
    if t > now_ms {
        slot -= TimeDelta::days(1);
        t = local_ms(slot);
    }
    last_run.unwrap_or(0) < t && now_ms - t < 12 * 3_600_000
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(h: u32, m: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 11, 24, h, m, 0)
            .earliest()
            .unwrap()
    }

    #[test]
    fn runs_once_after_the_slot_and_catches_up_within_12h() {
        assert!(!due_at(Some("03:00"), None, at(2, 59)));
        assert!(due_at(Some("03:00"), None, at(3, 0)));
        assert!(!due_at(
            Some("03:00"),
            Some(at(3, 0).timestamp_millis()),
            at(3, 30)
        ));
        assert!(due_at(
            Some("03:00"),
            Some(at(2, 0).timestamp_millis() - 86_400_000),
            at(14, 0)
        ));
        assert!(!due_at(Some("03:00"), None, at(15, 1)));
    }

    #[test]
    fn handles_a_slot_from_yesterday() {
        assert!(due_at(Some("23:00"), None, at(1, 0)));
        assert!(!due_at(Some("bad"), None, at(3, 0)));
        assert!(!due_at(None, None, at(3, 0)));
        assert!(due_at(Some(" 3:00 "), None, at(3, 0)));
    }

    #[test]
    fn sets_up_and_syncs_a_wiki_with_a_local_remote() {
        let tmp = tempfile::tempdir().unwrap();
        let remote = tmp.path().join("remote.git").to_string_lossy().into_owned();
        let wiki = tmp.path().join("wiki").to_string_lossy().into_owned();
        std::fs::create_dir_all(&remote).unwrap();
        git(&remote, &["init", "-q", "--bare", "-b", "main"]).unwrap();

        init_wiki(&wiki, None).unwrap();
        assert!(Path::new(&wiki).join("index.md").exists());
        assert_eq!(sync_wiki(&wiki, "wiki: first").unwrap(), "committed");
        assert_eq!(
            sync_wiki(&wiki, "wiki: again").unwrap(),
            "nothing to commit"
        );

        init_wiki(&wiki, Some("/nowhere")).unwrap();
        init_wiki(&wiki, Some(&remote)).unwrap();
        assert_eq!(
            remote_url(&wiki, "origin").as_deref(),
            Some(remote.as_str())
        );
        assert_eq!(
            sync_wiki(&wiki, "wiki: push").unwrap(),
            "nothing to commit, pushed"
        );
        std::fs::write(Path::new(&wiki).join("note.md"), "hi\n").unwrap();
        assert_eq!(
            sync_wiki(&wiki, "wiki: note").unwrap(),
            "committed, pulled, pushed"
        );
        assert_eq!(
            git(&remote, &["log", "--format=%s", "-n", "1", "main"]).unwrap(),
            "wiki: note"
        );

        let plain = tmp.path().join("plain").to_string_lossy().into_owned();
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(sync_wiki(&plain, "x").unwrap(), "not a git repo");
    }
}
