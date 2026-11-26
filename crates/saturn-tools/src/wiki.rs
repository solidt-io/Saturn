use std::path::Path;
use std::sync::LazyLock;

use chrono::{DateTime, Local, NaiveDateTime, NaiveTime, TimeDelta, TimeZone};
use regex::Regex;
use saturn_base::git::{git, is_repo, remote_url, try_git};
use saturn_base::protocol::{Guide, Skill, WikiFile, WikiPage};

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

pub const AGENTS_FILE: &str = "AGENTS.md";
const SKILLS_DIR: &str = "skills";
const MAX_PAGES: usize = 5000;

fn modified(p: &Path) -> i64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// A page path inside the wiki: relative, a .md file, and not through .git or another hidden folder.
pub fn page_path(root: &str, rel: &str) -> anyhow::Result<std::path::PathBuf> {
    let rel = rel.trim().trim_start_matches("./");
    let p = Path::new(rel);
    let plain = p.components().all(|c| match c {
        std::path::Component::Normal(s) => !s.to_string_lossy().starts_with('.'),
        _ => false,
    });
    if rel.is_empty() || !plain {
        anyhow::bail!("{rel:?} is not a path inside the wiki");
    }
    if p.extension().and_then(|e| e.to_str()) != Some("md") {
        anyhow::bail!("only markdown files (.md) can be edited here");
    }
    Ok(Path::new(root).join(p))
}

/// Every markdown file in the wiki, newest first; hidden folders such as .git are skipped.
pub fn pages(root: &str) -> Vec<WikiPage> {
    let mut out = Vec::new();
    let mut dirs = vec![std::path::PathBuf::from(root)];
    while let Some(dir) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if name.ends_with(".md") && out.len() < MAX_PAGES {
                let rel = p
                    .strip_prefix(root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .into_owned();
                out.push(WikiPage {
                    updated_at: modified(&p),
                    path: rel,
                });
            }
        }
    }
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.path.cmp(&b.path)));
    out
}

pub fn read_page(root: &str, rel: &str) -> anyhow::Result<WikiFile> {
    let p = page_path(root, rel)?;
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    Ok(WikiFile {
        path: rel.trim().trim_start_matches("./").to_string(),
        text,
        updated_at: modified(&p),
    })
}

/// Writes a page. With `seen`, the time the editor loaded it, a page changed on disk since then is refused
/// instead of overwritten.
pub fn write_page(
    root: &str,
    rel: &str,
    text: &str,
    seen: Option<i64>,
) -> anyhow::Result<WikiFile> {
    let p = page_path(root, rel)?;
    if let Some(seen) = seen
        && p.exists()
        && modified(&p) != seen
    {
        anyhow::bail!("{rel} changed on disk since you opened it; reload it first");
    }
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&p, text)?;
    read_page(root, rel)
}

pub fn remove_page(root: &str, rel: &str) -> anyhow::Result<()> {
    std::fs::remove_file(page_path(root, rel)?)?;
    Ok(())
}

/// The description: line of a SKILL.md frontmatter, else its first line of prose.
fn skill_description(text: &str) -> String {
    let mut lines = text.lines();
    if text.starts_with("---") {
        lines.next();
        for l in lines.by_ref() {
            if l.trim() == "---" {
                break;
            }
            if let Some(d) = l.strip_prefix("description:") {
                return d.trim().trim_matches('"').to_string();
            }
        }
    }
    lines
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .unwrap_or("")
        .to_string()
}

pub fn skill_path(name: &str) -> String {
    format!("{SKILLS_DIR}/{name}/SKILL.md")
}

pub fn guide(root: &str) -> Guide {
    let agents = std::fs::read_to_string(Path::new(root).join(AGENTS_FILE))
        .ok()
        .filter(|t| !t.trim().is_empty());
    let mut skills: Vec<Skill> = std::fs::read_dir(Path::new(root).join(SKILLS_DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(e.path().join("SKILL.md")).ok()?;
            (!name.starts_with('.')).then(|| Skill {
                description: skill_description(&text),
                path: skill_path(&name),
                name,
            })
        })
        .collect();
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    Guide { agents, skills }
}

#[cfg(test)]
mod page_tests {
    use super::*;

    #[test]
    fn pages_stay_inside_the_wiki_and_skip_hidden_folders() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().to_str().unwrap();
        for bad in [
            "../x.md",
            "/etc/x.md",
            ".git/x.md",
            "a/.hidden/x.md",
            "notes.txt",
            "",
        ] {
            assert!(page_path(root, bad).is_err(), "{bad}");
        }
        write_page(root, "projects/a/notes.md", "# A\n", None).unwrap();
        std::fs::create_dir_all(d.path().join(".git")).unwrap();
        std::fs::write(d.path().join(".git/HEAD.md"), "x").unwrap();
        let got: Vec<String> = pages(root).into_iter().map(|p| p.path).collect();
        assert_eq!(got, vec!["projects/a/notes.md"]);
        assert_eq!(read_page(root, "missing.md").unwrap().text, "");
    }

    #[test]
    fn a_page_changed_on_disk_is_not_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().to_str().unwrap();
        let first = write_page(root, "a.md", "one", None).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(d.path().join("a.md"), "edited elsewhere").unwrap();
        assert!(write_page(root, "a.md", "two", Some(first.updated_at)).is_err());
        let now = read_page(root, "a.md").unwrap();
        assert_eq!(
            write_page(root, "a.md", "two", Some(now.updated_at))
                .unwrap()
                .text,
            "two"
        );
    }

    #[test]
    fn the_guide_is_agents_md_and_the_skills_beside_it() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().to_str().unwrap();
        assert_eq!(guide(root), Guide::default());
        write_page(root, "AGENTS.md", "Use bun.\n", None).unwrap();
        write_page(
            root,
            &skill_path("release"),
            "---\nname: release\ndescription: \"How we cut a release\"\n---\n\nSteps\n",
            None,
        )
        .unwrap();
        write_page(
            root,
            &skill_path("review"),
            "# Review\n\nRead the diff twice.\n",
            None,
        )
        .unwrap();
        let g = guide(root);
        assert_eq!(g.agents.as_deref(), Some("Use bun.\n"));
        let s: Vec<(&str, &str)> = g
            .skills
            .iter()
            .map(|s| (s.name.as_str(), s.description.as_str()))
            .collect();
        assert_eq!(
            s,
            vec![
                ("release", "How we cut a release"),
                ("review", "Read the diff twice.")
            ]
        );
    }
}
