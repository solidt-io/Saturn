//! Port of packages/daemon/src/tests.ts: runs a test command and reads its result from a JUnit report or,
//! failing that, from the summary lines and file:line locations in its output.

use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::UNIX_EPOCH;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use regex::{Captures, Regex};
use saturn_base::paths::normalize as normalize_path;
use saturn_base::protocol::{TestFailure, TestRun, TestStatus};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::js;

const MAX_OUTPUT: usize = 200_000;
const MAX_FAILURES: usize = 50;

static ANSI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\r")
        .expect("static regex")
});

pub fn strip_ansi(s: &str) -> String {
    ANSI.replace_all(s, "").into_owned()
}

const EXT: &str = "ts|tsx|mts|cts|js|jsx|mjs|cjs|vue|svelte|py|rs|go|php|lua|rb|java|kt|c|cc|cpp|h|hpp|cs|swift|ex|exs|nix|zig";

/// The TS pattern is `(?:file://)?((?:(?<!\w)[A-Za-z]:)?<path>):line(:col)?`. The regex crate has no
/// lookbehind, so the optional drive letter is added back in `drive_start` instead.
static LOC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?:file://)?([\w.@~+/-]*?[\w@+-]+\.(?:{EXT})):(\d+)(?::(\d+))?"
    ))
    .expect("static regex")
});

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Where the file group starts once a preceding `C:` drive letter (not itself inside a word) is included.
fn drive_start(text: &str, start: usize) -> usize {
    let before: Vec<char> = text[..start].chars().rev().take(3).collect();
    match before.as_slice() {
        [':', d, rest @ ..]
            if d.is_ascii_alphabetic() && rest.first().is_none_or(|c| !is_word(*c)) =>
        {
            start - 2
        }
        _ => start,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Location {
    pub file: String,
    pub line: u32,
    pub col: Option<u32>,
}

/// Node's path.relative for two absolute paths.
fn relative(from: &str, to: &str) -> String {
    let a = normalize_path(Path::new(from));
    let b = normalize_path(Path::new(to));
    let a: Vec<&str> = a.split('/').filter(|s| !s.is_empty()).collect();
    let b: Vec<&str> = b.split('/').filter(|s| !s.is_empty()).collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut out: Vec<&str> = vec![".."; a.len() - common];
    out.extend(&b[common..]);
    out.join("/")
}

fn abs_cwd(cwd: &str) -> String {
    if cwd.starts_with('/') {
        cwd.into()
    } else {
        saturn_base::paths::resolve(cwd)
    }
}

fn normalize(file: &str, cwd: &str) -> Option<String> {
    let f = file.strip_prefix("file://").unwrap_or(file);
    let mut f = f.strip_prefix("./").unwrap_or(f).to_string();
    if f.starts_with('/') {
        let rel = relative(&abs_cwd(cwd), &f);
        if rel.starts_with("..") {
            return None;
        }
        f = rel;
    }
    if f.contains("node_modules/") || f.starts_with("node:") || f.contains("/.pnpm/") {
        return None;
    }
    Some(f)
}

fn is_file(cwd: &str, f: &str) -> bool {
    Path::new(cwd).join(f).is_file()
}

pub fn locations(text: &str, cwd: &str, must_exist: bool) -> Vec<Location> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let text = strip_ansi(text);
    for m in LOC.captures_iter(&text) {
        let Some(g) = m.get(1) else { continue };
        let file = &text[drive_start(&text, g.start())..g.end()];
        let Some(f) = normalize(file, cwd) else {
            continue;
        };
        if must_exist && !is_file(cwd, &f) {
            continue;
        }
        let Ok(line) = m[2].parse::<u32>() else {
            continue;
        };
        if !seen.insert(format!("{f}:{line}")) {
            continue;
        }
        out.push(Location {
            file: f,
            line,
            col: m.get(3).and_then(|c| c.as_str().parse().ok()),
        });
    }
    out
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Parsed {
    pub passed: u32,
    pub failed: u32,
    pub skipped: u32,
    pub failures: Vec<TestFailure>,
}

/// An element as fast-xml-parser sees it: attributes, child elements and its trimmed own text.
#[derive(Default, Debug)]
struct Node {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
    text: String,
}

impl Node {
    fn attr(&self, k: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    }
    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
    fn first(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }
}

/// The entities fast-xml-parser decodes with htmlEntities on, on top of the five XML ones.
fn entity(name: &str) -> Option<&'static str> {
    Some(match name {
        "lt" => "<",
        "gt" => ">",
        "amp" => "&",
        "apos" => "'",
        "quot" => "\"",
        "nbsp" => "\u{a0}",
        "cent" => "¢",
        "pound" => "£",
        "yen" => "¥",
        "euro" => "€",
        "copy" => "©",
        "reg" => "®",
        "inr" => "₹",
        _ => return None,
    })
}

fn char_ref(name: &str) -> Option<char> {
    let n = name.strip_prefix('#')?;
    let code = match n.strip_prefix('x').or_else(|| n.strip_prefix('X')) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => n.parse().ok()?,
    };
    char::from_u32(code)
}

/// Unknown entities stay as written, as in fast-xml-parser.
fn reference(name: &str) -> String {
    if let Some(c) = char_ref(name) {
        return c.to_string();
    }
    entity(name)
        .map(Into::into)
        .unwrap_or_else(|| format!("&{name};"))
}

fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find(';') {
            Some(j) if j > 0 && !after[..j].contains(|c: char| c.is_whitespace() || c == '&') => {
                out.push_str(&reference(&after[..j]));
                rest = &after[j + 1..];
            }
            _ => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn element(e: &BytesStart<'_>) -> Node {
    let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
    let attrs = e
        .attributes()
        .with_checks(false)
        .flatten()
        .map(|a| {
            (
                String::from_utf8_lossy(a.key.as_ref()).into_owned(),
                unescape(&String::from_utf8_lossy(&a.value)),
            )
        })
        .collect();
    Node {
        name,
        attrs,
        ..Node::default()
    }
}

/// A lenient tree: reading stops at the first syntax error and keeps what it has, the way a truncated
/// report still yields the cases written before the runner died.
fn parse_xml(xml: &str) -> Node {
    let mut reader = Reader::from_str(xml);
    let cfg = reader.config_mut();
    cfg.check_end_names = false;
    cfg.allow_unmatched_ends = true;
    cfg.allow_dangling_amp = true;
    let mut stack = vec![Node::default()];
    loop {
        let ev = match reader.read_event() {
            Ok(Event::Eof) | Err(_) => break,
            Ok(ev) => ev,
        };
        let Some(top) = stack.last_mut() else { break };
        match ev {
            Event::Start(e) => stack.push(element(&e)),
            Event::Empty(e) => top.children.push(element(&e)),
            Event::Text(t) => top.text.push_str(&String::from_utf8_lossy(&t.into_inner())),
            Event::CData(t) => top
                .text
                .push_str(&String::from_utf8_lossy(&t.into_inner()).replace('&', "&amp;")),
            Event::GeneralRef(r) => {
                top.text.push('&');
                top.text.push_str(&String::from_utf8_lossy(&r.into_inner()));
                top.text.push(';');
            }
            Event::End(_) => {
                if stack.len() > 1
                    && let Some(done) = stack.pop()
                    && let Some(parent) = stack.last_mut()
                {
                    parent.children.push(done);
                }
            }
            _ => {}
        }
    }
    while stack.len() > 1 {
        if let Some(done) = stack.pop()
            && let Some(parent) = stack.last_mut()
        {
            parent.children.push(done);
        }
    }
    let mut root = stack.pop().unwrap_or_default();
    fn finish(n: &mut Node) {
        n.text = unescape(n.text.trim());
        n.children.iter_mut().for_each(finish);
    }
    finish(&mut root);
    root
}

fn text_of(n: &Node) -> String {
    [n.attr("message").unwrap_or(""), n.text.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn parse_junit(xml: &str, cwd: &str, must_exist: bool) -> Parsed {
    let doc = parse_xml(xml);
    let mut suites: Vec<&Node> = Vec::new();
    fn walk<'a>(n: &'a Node, suites: &mut Vec<&'a Node>) {
        for s in n.all("testsuite") {
            suites.push(s);
            walk(s, suites);
        }
    }
    if let Some(ts) = doc.first("testsuites") {
        suites.push(ts);
        walk(ts, &mut suites);
    }
    walk(&doc, &mut suites);
    let mut r = Parsed::default();
    for s in suites {
        for c in s.all("testcase") {
            if let Some(fail) = c.first("failure").or_else(|| c.first("error")) {
                r.failed += 1;
                if r.failures.len() >= MAX_FAILURES {
                    continue;
                }
                let msg = text_of(fail);
                let attr_file = c.attr("file").and_then(|f| normalize(f, cwd));
                let loc = locations(&msg, cwd, must_exist).into_iter().next();
                let head = msg
                    .split('\n')
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .take(2)
                    .collect::<Vec<_>>()
                    .join("\n");
                let name = [c.attr("classname"), c.attr("name")]
                    .into_iter()
                    .flatten()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" › ");
                let attr_line = c.attr("line").and_then(|l| l.trim().parse().ok());
                r.failures.push(TestFailure {
                    name,
                    file: loc.as_ref().map(|l| l.file.clone()).or(attr_file),
                    line: loc.as_ref().map(|l| l.line).or(attr_line),
                    col: loc.and_then(|l| l.col),
                    message: js::head(&head, 500),
                });
            } else if c.first("skipped").is_some() {
                r.skipped += 1;
            } else {
                r.passed += 1;
            }
        }
    }
    r
}

#[derive(Default)]
struct Counts {
    passed: Option<u32>,
    failed: Option<u32>,
    skipped: Option<u32>,
}

type Map = fn(&Captures<'_>) -> Counts;

fn n(m: &Captures<'_>, i: usize) -> u32 {
    m.get(i).and_then(|x| x.as_str().parse().ok()).unwrap_or(0)
}

fn summary(re: &str, map: Map) -> (Regex, Map) {
    (Regex::new(re).expect("static regex"), map)
}

static SUMMARIES: LazyLock<Vec<(Regex, Map)>> = LazyLock::new(|| {
    vec![
        summary(
            r"test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored",
            |m| Counts {
                passed: Some(n(m, 1)),
                failed: Some(n(m, 2)),
                skipped: Some(n(m, 3)),
            },
        ),
        summary(
            r"Tests?\s+(?:(\d+) failed\s*\|\s*)?(?:(\d+) passed)?(?:\s*\|\s*(\d+) skipped)?\s*\(\d+\)",
            |m| Counts {
                failed: Some(n(m, 1)),
                passed: Some(n(m, 2)),
                skipped: Some(n(m, 3)),
            },
        ),
        summary(
            r"Tests:\s+(?:(\d+) failed, )?(?:(\d+) skipped, )?(?:(\d+) passed, )?\d+ total",
            |m| Counts {
                failed: Some(n(m, 1)),
                skipped: Some(n(m, 2)),
                passed: Some(n(m, 3)),
            },
        ),
        summary(
            r"=+ (?:(\d+) failed)?,? ?(?:(\d+) passed)?,? ?(?:(\d+) skipped)?.* in [\d.]+s",
            |m| Counts {
                failed: Some(n(m, 1)),
                passed: Some(n(m, 2)),
                skipped: Some(n(m, 3)),
            },
        ),
        summary(
            r"(?m)^[ℹ#] tests \d+\n[ℹ#] suites \d+\n[ℹ#] pass (\d+)\n[ℹ#] fail (\d+)\n(?:[ℹ#] cancelled \d+\n)?[ℹ#] skipped (\d+)",
            |m| Counts {
                passed: Some(n(m, 1)),
                failed: Some(n(m, 2)),
                skipped: Some(n(m, 3)),
            },
        ),
        summary(
            r"(?m)^ {2}(\d+) (failed|flaky|skipped|passed)(?: \([\d.]+m?s\))?$",
            |m| {
                let v = Some(n(m, 1));
                match &m[2] {
                    "failed" => Counts {
                        failed: v,
                        ..Counts::default()
                    },
                    "skipped" => Counts {
                        skipped: v,
                        ..Counts::default()
                    },
                    _ => Counts {
                        passed: v,
                        ..Counts::default()
                    },
                }
            },
        ),
    ]
});

pub fn parse_output(output: &str, cwd: &str, must_exist: bool) -> Parsed {
    let text = strip_ansi(output);
    let mut r = Parsed::default();
    for (re, map) in SUMMARIES.iter() {
        let all: Vec<Captures<'_>> = re.captures_iter(&text).collect();
        if all.is_empty() {
            continue;
        }
        for m in &all {
            let v = map(m);
            r.passed += v.passed.unwrap_or(0);
            r.failed += v.failed.unwrap_or(0);
            r.skipped += v.skipped.unwrap_or(0);
        }
        break;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let mut seen = HashSet::new();
    let mut i = 0;
    while i < lines.len() && r.failures.len() < MAX_FAILURES {
        for loc in locations(lines[i], cwd, must_exist) {
            if !seen.insert(format!("{}:{}", loc.file, loc.line)) {
                continue;
            }
            let (name, message) = nearest_message(&lines, i);
            r.failures.push(TestFailure {
                name,
                file: Some(loc.file),
                line: Some(loc.line),
                col: loc.col,
                message,
            });
        }
        i += 1;
    }
    r
}

static NOISE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^at |^\d+ \||^[|^~ ]+$").expect("static regex"));
static FAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:FAIL|✗|×|✕|---\s*FAIL:|FAILED)\s+(.+)").expect("static regex")
});
static ERRORISH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)Error|assert|expected").expect("static regex"));

fn nearest_message(lines: &[&str], i: usize) -> (String, String) {
    let mut name = String::new();
    let own = lines[i].trim();
    let mut message = own.to_string();
    for j in (i.saturating_sub(15)..=i).rev() {
        let l = lines[j].trim();
        if message.is_empty() || NOISE.is_match(&message) {
            message = l.into();
        }
        if let Some(fail) = FAIL.captures(l) {
            name = fail[1].trim().into();
            break;
        }
        if ERRORISH.is_match(l) && message == own {
            message = l.into();
        }
    }
    (js::head(&name, 200), js::head(&message, 500))
}

fn report_path(cwd: &str, report: &str) -> PathBuf {
    if report.starts_with('/') {
        PathBuf::from(report)
    } else {
        Path::new(cwd).join(report)
    }
}

fn mtime_ms(f: &Path) -> Option<i64> {
    let t = std::fs::metadata(f).ok()?.modified().ok()?;
    Some(t.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64)
}

pub fn summarize(
    output: &str,
    code: Option<i32>,
    cwd: &str,
    report: Option<&str>,
    since: i64,
) -> Parsed {
    let mut parsed: Option<Parsed> = None;
    if let Some(report) = report {
        let f = report_path(cwd, report);
        if mtime_ms(&f).is_some_and(|m| m >= since - 1000)
            && let Ok(xml) = std::fs::read_to_string(&f)
        {
            parsed = Some(parse_junit(&xml, cwd, true));
        }
    }
    let mut parsed = match parsed {
        Some(p) if p.passed + p.failed + p.skipped > 0 => p,
        _ => parse_output(output, cwd, true),
    };
    if code == Some(0) && parsed.failed == 0 {
        parsed.failures = Vec::new();
    }
    parsed
}

pub struct RunOpts {
    pub run: TestRun,
    pub shell: String,
    pub report: Option<String>,
    pub env: BTreeMap<String, String>,
    pub update: Box<dyn FnMut(&TestRun) + Send>,
}

/// Bytes a reader got that end in the middle of a UTF-8 sequence wait for the next chunk.
fn decode(pending: &mut Vec<u8>, chunk: &[u8]) -> String {
    pending.extend_from_slice(chunk);
    let keep = match std::str::from_utf8(pending) {
        Ok(_) => 0,
        Err(e) if e.error_len().is_none() => pending.len() - e.valid_up_to(),
        Err(_) => 0,
    };
    let rest = pending.split_off(pending.len() - keep);
    let out = String::from_utf8_lossy(pending).into_owned();
    *pending = rest;
    out
}

fn tail(s: &str, n: usize) -> &str {
    if s.len() <= n {
        return s;
    }
    let mut i = s.len() - n;
    while !s.is_char_boundary(i) {
        i += 1;
    }
    &s[i..]
}

fn append(out: &Mutex<String>, text: &str) {
    if let Ok(mut out) = out.lock() {
        out.push_str(text);
        if out.len() > MAX_OUTPUT * 3 / 2 {
            *out = tail(&out, MAX_OUTPUT).to_string();
        }
    }
}

async fn pump(mut r: impl tokio::io::AsyncRead + Unpin, out: Arc<Mutex<String>>) {
    let mut buf = vec![0u8; 16 * 1024];
    let mut pending = Vec::new();
    loop {
        match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => append(&out, &decode(&mut pending, &buf[..n])),
        }
    }
    if !pending.is_empty() {
        append(&out, &String::from_utf8_lossy(&pending));
    }
}

fn spawn_error(shell: &str, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => format!("Error: spawn {shell} ENOENT"),
        _ => format!("Error: spawn {shell} {e}"),
    }
}

/// Clears an old report before the run so a stale one is never read back. Like the TS version, that part
/// fails synchronously; the returned future runs the command and always resolves to the finished run.
pub fn run_test(o: RunOpts) -> anyhow::Result<impl Future<Output = TestRun> + Send + 'static> {
    if let Some(report) = &o.report {
        let f = report_path(&o.run.cwd, report);
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        if let Some(dir) = f.parent() {
            std::fs::create_dir_all(dir)?;
        }
    }
    Ok(async move {
        let RunOpts {
            mut run,
            shell,
            report,
            env,
            mut update,
        } = o;
        let mut cmd = Command::new(&shell);
        cmd.args(["-lc", &run.command])
            .current_dir(&run.cwd)
            .envs(&env)
            .envs([("CI", "1"), ("FORCE_COLOR", "0"), ("NO_COLOR", "1")])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                run.status = TestStatus::Error;
                run.ended_at = Some(js::now_ms());
                run.output = spawn_error(&shell, &e);
                update(&run);
                return run;
            }
        };
        let out = Arc::new(Mutex::new(String::new()));
        let (so, se) = (child.stdout.take(), child.stderr.take());
        let (o1, o2) = (out.clone(), out.clone());
        let read = async move {
            if let Some(s) = so {
                pump(s, o1).await;
            }
        };
        let read_err = async move {
            if let Some(s) = se {
                pump(s, o2).await;
            }
        };
        let (status, _, _) = tokio::join!(child.wait(), read, read_err);
        let code = match status {
            Ok(s) => s.code(),
            Err(e) => {
                run.status = TestStatus::Error;
                run.ended_at = Some(js::now_ms());
                run.output = format!("Error: {e}");
                update(&run);
                return run;
            }
        };
        let text = out.lock().map(|s| s.clone()).unwrap_or_default();
        let p = summarize(&text, code, &run.cwd, report.as_deref(), run.started_at);
        let failed = code != Some(0) || p.failed > 0;
        run.status = if failed {
            TestStatus::Failed
        } else {
            TestStatus::Passed
        };
        run.ended_at = Some(js::now_ms());
        run.passed = p.passed;
        run.failed = if failed { p.failed.max(1) } else { 0 };
        run.skipped = p.skipped;
        run.failures = p.failures;
        run.output = tail(&text, MAX_OUTPUT).to_string();
        update(&run);
        run
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_repo(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::Builder::new()
            .prefix("saturn-test-")
            .tempdir()
            .expect("tempdir");
        for (name, body) in files {
            let p = dir.path().join(name);
            fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
            fs::write(p, body).expect("write");
        }
        dir
    }

    fn loc(file: &str, line: u32, col: Option<u32>) -> Location {
        Location {
            file: file.into(),
            line,
            col,
        }
    }

    fn repo() -> (tempfile::TempDir, String) {
        let d = temp_repo(&[("src/math.ts", "x"), ("test/math.test.ts", "x")]);
        let p = d.path().to_string_lossy().into_owned();
        (d, p)
    }

    #[test]
    fn finds_file_line_inside_the_repo_only() {
        let (_d, dir) = repo();
        let text = format!(
            "at x (file://{dir}/test/math.test.ts:10:5)\n at node_modules/vitest/a.js:3\n ❯ src/math.ts:4\n /etc/passwd.c:1\n ghost.ts:9"
        );
        assert_eq!(
            locations(&text, &dir, true),
            vec![
                loc("test/math.test.ts", 10, Some(5)),
                loc("src/math.ts", 4, None)
            ]
        );
    }

    #[test]
    fn keeps_a_drive_letter_only_outside_a_word() {
        assert_eq!(
            locations("at C:/app/x.ts:3", "/", false),
            vec![loc("C:/app/x.ts", 3, None)]
        );
        assert_eq!(
            locations("ab:src/x.ts:3", "/", false),
            vec![loc("src/x.ts", 3, None)]
        );
    }

    #[test]
    fn parses_junit_from_vitest_and_node_test() {
        let (_d, dir) = repo();
        let vitest = r#"<testsuites><testsuite name="a"><testcase classname="test/math.test.ts" name="ok"/><testcase classname="test/math.test.ts" name="bad"><failure message="expected 1 to be 2">AssertionError
 ❯ test/math.test.ts:7:3</failure></testcase><testcase name="s"><skipped/></testcase></testsuite></testsuites>"#;
        assert_eq!(
            parse_junit(vitest, &dir, true),
            Parsed {
                passed: 1,
                failed: 1,
                skipped: 1,
                failures: vec![TestFailure {
                    name: "test/math.test.ts › bad".into(),
                    file: Some("test/math.test.ts".into()),
                    line: Some(7),
                    col: Some(3),
                    message: "expected 1 to be 2\nAssertionError".into(),
                }],
            }
        );
        let node = format!(
            r#"<testsuites><testcase name="pct" classname="test" file="{dir}/test/math.test.ts" failure="x"><failure type="testCodeFailure" message="Expected equal:&#10;&#10;1 !== 2">at (file://{dir}/test/math.test.ts:10:10)</failure></testcase><testcase name="ok" classname="test"/></testsuites>"#
        );
        let r = parse_junit(&node, &dir, true);
        assert_eq!((r.passed, r.failed), (1, 1));
        assert_eq!(r.failures[0].file.as_deref(), Some("test/math.test.ts"));
        assert_eq!(r.failures[0].line, Some(10));
        assert_eq!(r.failures[0].message, "Expected equal:\n1 !== 2");
    }

    #[test]
    fn reads_junit_text_entities_and_cdata() {
        let r = parse_junit(
            r#"<testsuite><testcase name="a"><error><![CDATA[a < b &amp; c]]></error></testcase><testcase name="b"><failure>x &lt; y&nbsp;z</failure></testcase></testsuite>"#,
            "/",
            false,
        );
        assert_eq!(r.failed, 2);
        assert_eq!(r.failures[0].message, "a < b &amp; c");
        assert_eq!(r.failures[1].message, "x < y\u{a0}z");
    }

    #[test]
    fn reads_summaries_from_plain_output() {
        let (_d, dir) = repo();
        let p = |s: &str| {
            let r = parse_output(s, &dir, true);
            (r.passed, r.failed)
        };
        assert_eq!(
            p("test result: FAILED. 3 passed; 1 failed; 0 ignored"),
            (3, 1)
        );
        assert_eq!(p(" Tests  2 failed | 5 passed (7)"), (5, 2));
        assert_eq!(p("Tests:       1 failed, 4 passed, 5 total"), (4, 1));
        assert_eq!(p("==== 2 failed, 8 passed in 0.12s ===="), (8, 2));
        assert_eq!(
            p("ℹ tests 3\nℹ suites 0\nℹ pass 2\nℹ fail 1\nℹ cancelled 0\nℹ skipped 0"),
            (2, 1)
        );
        assert_eq!(p("  1 failed\n  1 flaky\n  4 passed (3.2s)"), (5, 1));
    }

    #[test]
    fn names_failures_from_the_lines_above() {
        let (_d, dir) = repo();
        let r = parse_output(
            "FAIL  test/math.test.ts > adds\nAssertionError: expected 1 to be 2\n ❯ test/math.test.ts:7:3",
            &dir,
            true,
        );
        assert_eq!(
            r.failures,
            vec![TestFailure {
                name: "test/math.test.ts > adds".into(),
                file: Some("test/math.test.ts".into()),
                line: Some(7),
                col: Some(3),
                message: "AssertionError: expected 1 to be 2".into(),
            }]
        );
    }

    #[test]
    fn never_reports_a_failing_exit_as_green() {
        let (_d, dir) = repo();
        let r = summarize("garbage", Some(0), &dir, None, js::now_ms());
        assert!(r.failures.is_empty());
    }

    #[test]
    fn strips_ansi() {
        assert_eq!(
            strip_ansi("\x1b[31mred\x1b[0m\r\n\x1b]8;;http://x\x07link\x1b]8;;\x07"),
            "red\nlink"
        );
    }

    #[test]
    fn decodes_split_utf8() {
        let mut pending = Vec::new();
        let b = "❯".as_bytes();
        assert_eq!(decode(&mut pending, &b[..1]), "");
        assert_eq!(decode(&mut pending, &b[1..]), "❯");
        assert_eq!(tail("aé", 1), "");
        assert_eq!(tail("abc", 2), "bc");
    }

    fn new_run(cwd: &str, command: &str) -> TestRun {
        TestRun {
            id: "r".into(),
            session_id: "s".into(),
            name: "t".into(),
            command: command.into(),
            cwd: cwd.into(),
            status: TestStatus::Running,
            started_at: js::now_ms(),
            ended_at: None,
            passed: 0,
            failed: 0,
            skipped: 0,
            failures: Vec::new(),
            output: String::new(),
        }
    }

    #[tokio::test]
    async fn runs_a_command_and_reads_its_report() {
        let (_d, dir) = repo();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let xml = r#"<testsuite><testcase name="a"/><testcase name="b"><failure message="boom">at test/math.test.ts:2</failure></testcase></testsuite>"#;
        let run = run_test(RunOpts {
            run: new_run(
                &dir,
                &format!("echo \"$X\"; printf '%s' '{xml}' > out/r.xml; exit 1"),
            ),
            shell: "sh".into(),
            report: Some("out/r.xml".into()),
            env: BTreeMap::from([("X".into(), "hello".into())]),
            update: Box::new(move |r| log.lock().expect("lock").push(r.status)),
        })
        .expect("prepare")
        .await;
        assert_eq!(run.status, TestStatus::Failed);
        assert_eq!((run.passed, run.failed), (1, 1));
        assert_eq!(run.failures[0].line, Some(2));
        assert_eq!(run.output, "hello\n");
        assert!(run.ended_at.is_some());
        assert_eq!(*seen.lock().expect("lock"), vec![TestStatus::Failed]);
    }

    #[tokio::test]
    async fn fails_a_nonzero_exit_without_counts_and_reports_spawn_errors() {
        let (_d, dir) = repo();
        let run = run_test(RunOpts {
            run: new_run(&dir, "exit 3"),
            shell: "sh".into(),
            report: None,
            env: BTreeMap::new(),
            update: Box::new(|_| {}),
        })
        .expect("prepare")
        .await;
        assert_eq!((run.status, run.failed), (TestStatus::Failed, 1));
        let ok = run_test(RunOpts {
            run: new_run(
                &dir,
                "echo 'test result: ok. 2 passed; 0 failed; 1 ignored'",
            ),
            shell: "sh".into(),
            report: None,
            env: BTreeMap::new(),
            update: Box::new(|_| {}),
        })
        .expect("prepare")
        .await;
        assert_eq!(
            (ok.status, ok.passed, ok.skipped, ok.failed),
            (TestStatus::Passed, 2, 1, 0)
        );
        let bad = run_test(RunOpts {
            run: new_run(&dir, "true"),
            shell: "/no/such/shell".into(),
            report: None,
            env: BTreeMap::new(),
            update: Box::new(|_| {}),
        })
        .expect("prepare")
        .await;
        assert_eq!(bad.status, TestStatus::Error);
        assert_eq!(bad.output, "Error: spawn /no/such/shell ENOENT");
    }
}
