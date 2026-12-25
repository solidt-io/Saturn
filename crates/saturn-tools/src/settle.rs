use std::path::Path;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use regex::Regex;
use saturn_base::argv::{display, fill_template, vars};
use saturn_base::git::{is_repo, try_git};
use saturn_base::paths::join;
use saturn_base::protocol::{Project, Session, TestRun, TestStatus};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use unicode_normalization::UnicodeNormalization;

pub const PENDING: &str = "_Summarizing…_";
pub const TRANSCRIPT_CHARS: usize = 12_000;
pub const SLUG_MAX: usize = 48;
pub const SUMMARIZER_TIMEOUT: Duration = Duration::from_secs(300);

static OSC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)").unwrap());
static CSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]").unwrap());
static ESC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b[@-_]").unwrap());
static BLANKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());
static NON_SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
static FRONT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A---\n(?s:.*?)\n---\n").unwrap());

pub fn strip_ansi(text: &str) -> String {
    let plain = OSC.replace_all(text, "");
    let plain = CSI.replace_all(&plain, "");
    let plain = ESC.replace_all(&plain, "");
    let lines: Vec<String> = plain
        .split('\n')
        .map(|raw| {
            let mut line = raw.strip_suffix('\r').unwrap_or(raw);
            if let Some(cr) = line.rfind('\r') {
                line = &line[cr + 1..];
            }
            let mut out = String::new();
            for ch in line.chars() {
                if ch == '\u{8}' {
                    out.pop();
                } else if ch >= ' ' || ch == '\t' {
                    out.push(ch);
                }
            }
            out.trim_end().to_string()
        })
        .collect();
    BLANKS
        .replace_all(&lines.join("\n"), "\n\n")
        .trim()
        .to_string()
}

pub fn tail(text: &str) -> String {
    tail_max(text, TRANSCRIPT_CHARS)
}

pub fn tail_max(text: &str, max: usize) -> String {
    let n = text.chars().count();
    if n <= max {
        return text.to_string();
    }
    let start = text.char_indices().nth(n - max).map_or(0, |(i, _)| i);
    let cut = &text[start..];
    match cut.find('\n') {
        Some(nl) if cut[..nl].chars().count() < 400 => cut[nl + 1..].to_string(),
        _ => cut.to_string(),
    }
}

pub fn slug(text: &str) -> String {
    slug_max(text, SLUG_MAX)
}

pub fn slug_max(text: &str, max: usize) -> String {
    let plain: String = text
        .nfkd()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .collect();
    let s = NON_SLUG
        .replace_all(&plain.to_lowercase(), "-")
        .trim_matches('-')
        .to_string();
    // Only ASCII is left, so a byte cut is a char cut.
    let cut = s[..s.len().min(max)].trim_end_matches('-');
    if cut.is_empty() {
        "session".into()
    } else {
        cut.into()
    }
}

pub fn settle_dir(project: &Project, wiki: Option<&str>, data: &str) -> String {
    if let Some(w) = project.wiki.as_deref().filter(|w| !w.is_empty()) {
        return w.into();
    }
    match wiki.filter(|w| !w.is_empty()) {
        Some(w) if project.id == "wiki" => w.into(),
        Some(w) => join(w, &format!("projects/{}", slug(&project.name))),
        None => join(data, &format!("settled/{}", slug(&project.name))),
    }
}

fn iso(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn settle_file(dir: &str, s: &Session, at: i64) -> String {
    if let Some(p) = s
        .summary_path
        .as_deref()
        .filter(|p| p.starts_with(&format!("{dir}/")))
    {
        return p.into();
    }
    let date = &iso(at)[..10];
    let base = join(dir, &format!("sessions/{date}-{}", slug(&s.title)));
    let mut file = format!("{base}.md");
    let mut i = 2;
    while Path::new(&file).exists() {
        file = format!("{base}-{i}.md");
        i += 1;
    }
    file
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct GitFacts {
    pub commits: Vec<String>,
    pub status: Vec<String>,
    pub diffstat: Option<String>,
}

fn nonempty_lines(s: &str) -> impl Iterator<Item = String> + '_ {
    s.split('\n').filter(|l| !l.is_empty()).map(Into::into)
}

/// `since` is in ms, like every timestamp in the protocol.
pub fn git_facts(cwd: &str, since: i64) -> Option<GitFacts> {
    if !Path::new(cwd).exists() || !is_repo(cwd) {
        return None;
    }
    let since = format!("--since=@{}", since.div_euclid(1000));
    let log = try_git(cwd, &["log", &since, "--format=%h %s", "-n", "50"]);
    let status = try_git(cwd, &["status", "--short"]);
    let stat = try_git(cwd, &["diff", "--stat", "HEAD"]);
    Some(GitFacts {
        commits: log
            .as_deref()
            .map(|l| nonempty_lines(l).collect())
            .unwrap_or_default(),
        status: status
            .as_deref()
            .map(|l| nonempty_lines(l).take(50).collect())
            .unwrap_or_default(),
        diffstat: stat
            .filter(|s| !s.is_empty())
            .and_then(|s| s.split('\n').next_back().map(Into::into)),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettleFacts {
    pub session: Session,
    pub project: Project,
    pub settled_at: i64,
    pub runs: Vec<TestRun>,
    pub git: Option<GitFacts>,
    pub transcript: String,
    pub summary: String,
}

fn latest_runs(runs: &[TestRun]) -> Vec<&TestRun> {
    let mut sorted: Vec<&TestRun> = runs.iter().collect();
    sorted.sort_by_key(|r| std::cmp::Reverse(r.started_at));
    let mut out: Vec<&TestRun> = Vec::new();
    for r in sorted {
        if out.iter().any(|x| x.name == r.name) || r.status == TestStatus::Running {
            continue;
        }
        out.push(r);
    }
    out
}

fn yaml(v: Option<&str>) -> String {
    match v {
        None => "null".into(),
        Some(s) => serde_json::Value::from(s).to_string(),
    }
}

pub fn facts_block(f: &SettleFacts) -> String {
    let s = &f.session;
    let mut out: Vec<String> = Vec::new();
    if let Some(p) = s.prompt.as_deref().filter(|p| !p.is_empty()) {
        out.extend([
            "## Prompt".into(),
            String::new(),
            p.trim().into(),
            String::new(),
        ]);
    }
    if let Some(g) = f
        .git
        .as_ref()
        .filter(|g| !g.commits.is_empty() || !g.status.is_empty())
    {
        out.extend(["## Changes".into(), String::new()]);
        out.extend(g.commits.iter().map(|c| format!("- {c}")));
        if !g.status.is_empty() {
            if !g.commits.is_empty() {
                out.push(String::new());
            }
            out.extend(["Uncommitted:".into(), String::new(), "```".into()]);
            out.extend(g.status.iter().cloned());
            out.push("```".into());
        }
        if let Some(d) = g.diffstat.as_deref().filter(|d| !d.is_empty()) {
            out.extend([String::new(), d.trim().into()]);
        }
        out.push(String::new());
    }
    let runs = latest_runs(&f.runs);
    if !runs.is_empty() {
        out.extend(["## Tests".into(), String::new()]);
        for r in runs {
            out.push(format!(
                "- **{}** {}: {} passed, {} failed (`{}`)",
                r.name,
                r.status.as_str(),
                r.passed,
                r.failed,
                r.command
            ));
            for x in r.failures.iter().take(10) {
                let at = x
                    .file
                    .as_deref()
                    .filter(|f| !f.is_empty())
                    .map(|f| format!("{f}:{} ", x.line.unwrap_or(1)))
                    .unwrap_or_default();
                let msg = if x.message.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", x.message.split('\n').next().unwrap_or(""))
                };
                out.push(format!("  - {at}{}{msg}", x.name));
            }
        }
        out.push(String::new());
    }
    out.join("\n")
}

fn front_matter(s: &Session, project: &str, settled_at: i64) -> Vec<String> {
    let agent = [s.agent.as_deref(), s.model.as_deref()]
        .into_iter()
        .flatten()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    vec![
        "---".to_string(),
        format!("session: {}", s.id),
        format!("project: {}", yaml(Some(project))),
        format!("repo: {}", yaml(Some(&s.repo))),
        format!("branch: {}", yaml(s.branch.as_deref())),
        format!("kind: {}", s.kind.as_str()),
        format!(
            "agent: {}",
            yaml(Some(agent.as_str()).filter(|a| !a.is_empty()))
        ),
        format!("started: {}", iso(s.created_at)),
        format!("settled: {}", iso(settled_at)),
        "---".to_string(),
    ]
}

pub fn settle_markdown(f: &SettleFacts) -> String {
    let s = &f.session;
    let body = [
        format!("# {}", s.title),
        String::new(),
        "## Summary".into(),
        String::new(),
        f.summary.trim().into(),
        String::new(),
        facts_block(f),
        "## Transcript (tail)".into(),
        String::new(),
        "```text".into(),
        tail(&f.transcript).replace("```", "ˋˋˋ"),
        "```".into(),
        String::new(),
    ];
    let mut all = front_matter(s, &f.project.name, f.settled_at);
    all.push(String::new());
    all.extend(body);
    all.join("\n")
}

/// A thread settled in another app: its whole conversation, since there is no other copy to go back to.
pub fn imported_markdown(s: &Session, project: &Project, at: i64, conversation: &str) -> String {
    let front = front_matter(s, &project.name, at).join("\n");
    format!(
        "{front}\n\n# {}\n\n## Conversation\n\n{conversation}\n",
        s.title
    )
}

pub fn summary_prompt(f: &SettleFacts) -> String {
    let branch = f
        .session
        .branch
        .as_deref()
        .filter(|b| !b.is_empty())
        .map(|b| format!(", branch {b}"))
        .unwrap_or_default();
    [
        "You are closing a finished coding session. Read the facts and the end of its terminal transcript below.".to_string(),
        "Reply with markdown only, using exactly these three headings:".into(),
        "### What was done (2-4 sentences)".into(),
        "### Decisions (bullets, with the reason when it is visible)".into(),
        "### Open threads (bullets: unfinished work, failing tests, questions; or 'None')".into(),
        "Only state what the facts or transcript show. Do not run tools or edit files.".into(),
        String::new(),
        format!("Session: {}", f.session.title),
        format!("Project: {}{branch}", f.project.name),
        String::new(),
        facts_block(f),
        "## Transcript (tail)".into(),
        String::new(),
        tail_max(&f.transcript, 10_000),
    ]
    .join("\n")
}

pub fn search_body(md: &str) -> String {
    FRONT.replace(md, "").into_owned()
}

pub fn fill_summary(file: &str, summary: &str) -> std::io::Result<()> {
    let text = std::fs::read_to_string(file)?;
    if !text.contains(PENDING) {
        return Ok(());
    }
    std::fs::write(file, text.replacen(PENDING, summary.trim(), 1))
}

fn last_line(s: &str) -> String {
    strip_ansi(s)
        .trim()
        .split('\n')
        .next_back()
        .unwrap_or("")
        .to_string()
}

/// Runs the summarizer through the user's login shell. The prompt goes on stdin unless the template has {prompt}.
pub async fn run_summarizer(
    template: &str,
    prompt: &str,
    shell: &str,
    cwd: &str,
    timeout: Duration,
) -> anyhow::Result<String> {
    let uses_arg = template.contains("{prompt}");
    let argv = fill_template(
        template,
        &vars(&[("prompt", Some(if uses_arg { prompt } else { "" }))]),
    )?;
    let mut child = Command::new(shell)
        .args(["-lc", &display(&argv)])
        .current_dir(cwd)
        .env("SATURN_SETTLE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdin = child.stdin.take();
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let input = if uses_arg {
        String::new()
    } else {
        prompt.to_string()
    };
    let run = async {
        let feed = async move {
            if let Some(mut s) = stdin {
                // The command may exit without reading all of it; that is not an error.
                let _ = s.write_all(input.as_bytes()).await;
                let _ = s.shutdown().await;
            }
        };
        let read_out = async {
            let mut b = Vec::new();
            if let Some(p) = stdout.as_mut() {
                let _ = p.read_to_end(&mut b).await;
            }
            b
        };
        let read_err = async {
            let mut b = Vec::new();
            if let Some(p) = stderr.as_mut() {
                let _ = p.read_to_end(&mut b).await;
            }
            b
        };
        let ((), out, err, status) = tokio::join!(feed, read_out, read_err, child.wait());
        (out, err, status)
    };
    let Ok((out, err, status)) = tokio::time::timeout(timeout, run).await else {
        if let Some(pid) = child.id().and_then(|p| i32::try_from(p).ok()) {
            // SAFETY: kill only sends a signal to the child we spawned.
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
        anyhow::bail!(
            "summarizer timed out after {}s",
            (timeout.as_millis() as f64 / 1000.0).round()
        );
    };
    let status = status?;
    let text = strip_ansi(&String::from_utf8_lossy(&out))
        .trim()
        .to_string();
    if status.success() && !text.is_empty() {
        return Ok(text);
    }
    let mut msg = last_line(&String::from_utf8_lossy(&err));
    if msg.is_empty() {
        msg = format!(
            "summarizer exited {}",
            status.code().map_or("null".into(), |c| c.to_string())
        );
    }
    anyhow::bail!("{}", msg.chars().take(300).collect::<String>())
}

#[cfg(test)]
mod tests {
    use saturn_base::protocol::{Access, SessionKind, SessionStatus, SessionView, TestFailure};

    use super::*;

    fn project() -> Project {
        Project {
            id: "p1".into(),
            name: "My App".into(),
            repos: vec![saturn_base::protocol::Repo {
                name: "app".into(),
                path: "/x/app".into(),
                remote: None,
            }],
            wiki: None,
            created_at: 0,
            hidden: vec![],
        }
    }

    fn utc(y: i32, mo: u32, d: u32, h: u32) -> i64 {
        use chrono::TimeZone;
        Utc.with_ymd_and_hms(y, mo, d, h, 0, 0)
            .single()
            .map(|t| t.timestamp_millis())
            .unwrap_or_default()
    }

    fn session() -> Session {
        Session {
            id: "s1".into(),
            project_id: "p1".into(),
            repo: "app".into(),
            branch: Some("feat/rate-limit".into()),
            cwd: "/x/app".into(),
            kind: SessionKind::Agent,
            agent: Some("claude".into()),
            model: Some("opus".into()),
            command: vec!["sh".into()],
            title: "Add rate limiting to the API".into(),
            title_locked: false,
            status: SessionStatus::Idle,
            exit_code: None,
            archived: false,
            created_at: utc(2026, 11, 24, 9),
            last_activity: utc(2026, 11, 24, 10),
            prompt: Some("Add a token bucket rate limiter to /api".into()),
            settled_at: None,
            summary_path: None,
            view: SessionView::Terminal,
            driver: Some(saturn_base::protocol::ChatDriver::Claude),
            ref_: None,
            access: Access::Ask,
            parent_id: None,
            model_label: None,
            refs: Default::default(),
            effort: None,
        }
    }

    fn run(
        id: &str,
        status: TestStatus,
        started: i64,
        passed: u32,
        failed: u32,
        failures: Vec<TestFailure>,
    ) -> TestRun {
        TestRun {
            id: id.into(),
            session_id: "s1".into(),
            name: "unit".into(),
            command: "pnpm test".into(),
            cwd: "/x/app".into(),
            status,
            started_at: started,
            ended_at: Some(started + 1),
            passed,
            failed,
            skipped: 0,
            failures,
            output: String::new(),
        }
    }

    #[test]
    fn strips_terminal_escapes_and_carriage_return_redraws() {
        let raw = "\x1b[1;32mok\x1b[0m done\r\n\x1b]0;title\x07progress 10%\rprogress 100%\r\nab\x08c\r\n\r\n\r\n\r\nend";
        assert_eq!(strip_ansi(raw), "ok done\nprogress 100%\nac\n\nend");
    }

    #[test]
    fn slugs_titles_for_file_names() {
        assert_eq!(
            slug("Fix the flaky løgin test!"),
            "fix-the-flaky-l-gin-test"
        );
        assert_eq!(slug("Ærø café"), "r-cafe");
        assert_eq!(slug("???"), "session");
        assert_eq!(slug_max("abc def ghi", 4), "abc");
    }

    #[test]
    fn puts_summaries_in_the_projects_wiki_folder() {
        let p = project();
        assert_eq!(settle_dir(&p, Some("/w"), "/d"), "/w/projects/my-app");
        assert_eq!(
            settle_dir(
                &Project {
                    wiki: Some("/notes/app".into()),
                    ..p.clone()
                },
                Some("/w"),
                "/d"
            ),
            "/notes/app"
        );
        assert_eq!(settle_dir(&p, None, "/d"), "/d/settled/my-app");
        assert_eq!(
            settle_dir(
                &Project {
                    id: "wiki".into(),
                    ..p
                },
                Some("/w"),
                "/d"
            ),
            "/w"
        );
    }

    #[test]
    fn does_not_overwrite_another_sessions_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_string_lossy().into_owned();
        let at = utc(2026, 11, 24, 12);
        let first = settle_file(&dir, &session(), at);
        assert_eq!(
            first,
            format!("{dir}/sessions/2026-11-24-add-rate-limiting-to-the-api.md")
        );
        std::fs::write(tmp.path().join("x"), "").unwrap();
        std::fs::create_dir_all(tmp.path().join("sessions")).unwrap();
        std::fs::write(&first, "taken").unwrap();
        assert_eq!(
            settle_file(
                &dir,
                &Session {
                    id: "s2".into(),
                    ..session()
                },
                at
            ),
            format!("{dir}/sessions/2026-11-24-add-rate-limiting-to-the-api-2.md")
        );
        assert_eq!(
            settle_file(
                &dir,
                &Session {
                    summary_path: Some(first.clone()),
                    ..session()
                },
                at
            ),
            first
        );
    }

    #[test]
    fn writes_facts_tests_and_the_transcript_tail() {
        let failure = TestFailure {
            name: "limits".into(),
            file: Some("src/limit.ts".into()),
            line: Some(12),
            col: None,
            message: "expected 429\nmore".into(),
        };
        let facts = SettleFacts {
            session: session(),
            project: project(),
            settled_at: utc(2026, 11, 24, 12),
            runs: vec![
                run("r1", TestStatus::Failed, 2, 4, 1, vec![failure]),
                run("r0", TestStatus::Passed, 1, 5, 0, vec![]),
            ],
            git: Some(GitFacts {
                commits: vec!["abc123 add limiter".into()],
                status: vec![" M src/limit.ts".into()],
                diffstat: Some(" 1 file changed, 10 insertions(+)".into()),
            }),
            transcript: "line with ``` fence".into(),
            summary: PENDING.into(),
        };
        let md = settle_markdown(&facts);
        assert!(md.contains("branch: \"feat/rate-limit\""));
        assert!(md.contains("agent: \"claude opus\""));
        assert!(md.contains("started: 2026-11-24T09:00:00.000Z"));
        assert!(md.contains("# Add rate limiting to the API"));
        assert!(md.contains("## Prompt\n\nAdd a token bucket rate limiter to /api"));
        assert!(md.contains("- abc123 add limiter"));
        assert!(md.contains("- **unit** failed: 4 passed, 1 failed (`pnpm test`)"));
        assert!(md.contains("  - src/limit.ts:12 limits — expected 429"));
        assert_eq!(md.matches("**unit**").count(), 1);
        assert!(md.contains("line with ˋˋˋ fence"));
        assert!(!search_body(&md).contains("session: s1"));
        assert!(search_body(&md).starts_with("\n# Add rate limiting"));
        assert!(summary_prompt(&facts).contains("Project: My App, branch feat/rate-limit"));

        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("a.md").to_string_lossy().into_owned();
        std::fs::write(&f, &md).unwrap();
        fill_summary(&f, "### What was done\nAdded $& a limiter.").unwrap();
        assert!(
            std::fs::read_to_string(&f)
                .unwrap()
                .contains("## Summary\n\n### What was done\nAdded $& a limiter.")
        );
    }

    #[test]
    fn tails_at_a_line_break() {
        let text = (0..100)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let t = tail_max(&text, 30);
        assert!(t.starts_with("line "));
        assert!(t.ends_with("line 99"));
        assert!(t.chars().count() <= 30);
        assert_eq!(tail_max("short", 30), "short");
    }

    #[test]
    fn reads_git_facts() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_string_lossy().into_owned();
        assert_eq!(git_facts(&dir, 0), None);
        let g = |args: &[&str]| saturn_base::git::git(&dir, args).unwrap();
        g(&["init", "-q", "-b", "main"]);
        std::fs::write(tmp.path().join("a.txt"), "a\n").unwrap();
        g(&["add", "-A"]);
        g(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "first",
        ]);
        std::fs::write(tmp.path().join("a.txt"), "b\n").unwrap();
        let f = git_facts(&dir, 0).unwrap();
        assert_eq!(f.commits.len(), 1);
        assert!(f.commits[0].ends_with(" first"));
        assert_eq!(f.status, vec!["M a.txt"]);
        assert!(f.diffstat.unwrap().contains("1 file changed"));
    }

    #[tokio::test]
    async fn feeds_the_prompt_on_stdin_unless_the_template_has_prompt() {
        let cwd = std::env::temp_dir().to_string_lossy().into_owned();
        let t = SUMMARIZER_TIMEOUT;
        assert_eq!(
            run_summarizer("head -c 5", "hello world", "/bin/sh", &cwd, t)
                .await
                .unwrap(),
            "hello"
        );
        assert_eq!(
            run_summarizer("echo got {prompt}", "a 'b'", "/bin/sh", &cwd, t)
                .await
                .unwrap(),
            "got a 'b'"
        );
        let err = run_summarizer("sh -c 'echo nope >&2; exit 3'", "x", "/bin/sh", &cwd, t)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("nope"));
        let err = run_summarizer("sh -c 'exit 4'", "x", "/bin/sh", &cwd, t)
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "summarizer exited 4");
        let err = run_summarizer("sleep 5", "x", "/bin/sh", &cwd, Duration::from_millis(200))
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "summarizer timed out after 0s");
    }
}
