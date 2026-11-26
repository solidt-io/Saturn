//! Port of packages/protocol/src/logs.ts: groups raw container log lines into entries with level, message,
//! structured fields and folded stack traces.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::js;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LogEntry {
    pub id: usize,
    pub time: Option<f64>,
    pub level: Option<Level>,
    pub msg: String,
    pub fields: Vec<(String, String)>,
    pub json: Option<String>,
    pub stack: Vec<String>,
    pub raw: String,
}

/// What parseLine returns: a LogEntry without its id.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedLine {
    pub time: Option<f64>,
    pub level: Option<Level>,
    pub msg: String,
    pub fields: Vec<(String, String)>,
    pub json: Option<String>,
    pub stack: Vec<String>,
    pub raw: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Frame {
    pub file: String,
    pub line: u32,
    pub col: Option<u32>,
    #[serde(rename = "fn")]
    pub func: Option<String>,
    pub ours: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stamped {
    pub time: Option<f64>,
    pub text: String,
}

fn re(p: &str) -> Regex {
    Regex::new(p).expect("static regex")
}

macro_rules! regex {
    ($name:ident, $p:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| re($p));
    };
}

regex!(
    TS,
    r"^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})) ([^\r\n]*)$"
);
const MSG_KEYS: &[&str] = &["msg", "message", "event", "text"];
const LEVEL_KEYS: &[&str] = &["level", "lvl", "severity", "levelname", "log.level"];
const TIME_KEYS: &[&str] = &["time", "ts", "timestamp", "@timestamp", "date"];
const STACK_KEYS: &[&str] = &["stack", "stacktrace", "stack_trace", "exc_info", "trace"];
regex!(
    NOT_OURS,
    r"node_modules|^node:|^internal/|^<anonymous>$|site-packages|dist-packages|/usr/(local/)?lib/|/vendor/|/go/pkg/mod/|/rustc/|^runtime/|/\.cargo/registry/"
);
regex!(
    LV_ERROR,
    r"^(fatal|panic|crit|critical|error|err|alert|emerg|emergency|severe)$"
);
regex!(LV_WARN, r"^(warn|warning)$");
regex!(LV_INFO, r"^(info|notice|information)$");
regex!(LV_DEBUG, r"^(debug|trace|verbose|fine)$");
regex!(
    KV_LEVEL,
    r"(?i)(?:^|\s)(?:level|lvl|severity)=[\x22']?(\w+)"
);
regex!(
    WORD_LEVEL,
    r"\b(FATAL|PANIC|CRITICAL|ERROR|ERR|WARNING|WARN|INFO|NOTICE|DEBUG|TRACE)\b"
);
regex!(
    BRACKET_LEVEL,
    r"(?i)\[(fatal|error|warn|warning|info|debug|trace)\]"
);
regex!(
    ERROR_HEAD,
    r"^(Uncaught |Unhandled )?\w*(Error|Exception)\b:?"
);
regex!(TRACEBACK, r"^Traceback \(most recent call last\)");
regex!(LOGFMT, r#"(?:^|\s)([\w.-]+)=("(?:[^"\\]|\\.)*"|\S+)"#);
regex!(LOGFMT_SKIP, r"(?i)^(level|lvl|severity|time|ts|msg)$");
regex!(FRAME_AT, r"^\s+at\s");
regex!(FRAME_PY, r#"^\s+File ""#);
regex!(FRAME_PHP, r"^#\d+ ");
regex!(FRAME_MORE, r"^\s+\.\.\. \d+ (more|common frames)");
regex!(FRAME_CAUSED, r"^\s*Caused by:");
regex!(FRAME_GO, r"^\t\S+\.go:\d+");
regex!(FRAME_RUST, r"^\s+\d+: \S");
regex!(FRAME_GOROUTINE, r"^goroutine \d+ \[");
regex!(LEADING_SPACE, r"^\s");
regex!(
    PY_ERROR,
    r"^[\w.]+(Error|Exception|Exit|Interrupt|Warning)\b"
);
regex!(
    AT,
    r"^\s*at\s+(?:(.+?)\s+\()?(?:file://)?(.+?):(\d+)(?::(\d+))?\)?\s*$"
);
regex!(PY_FILE, r#"File "(.+?)", line (\d+)(?:, in (.+))?"#);
regex!(PHP_FRAME, r"^#\d+ (.+?)\((\d+)\): (.+)$");
regex!(
    BARE_FRAME,
    r"^\s*(?:at\s+)?(\S+\.(?:go|rs|php|rb|java|kt|ts|tsx|js|mjs|py|lua|c|cc|cpp|h)):(\d+)(?::(\d+))?"
);

pub fn split_timestamp(line: &str) -> Stamped {
    let Some(m) = TS.captures(line) else {
        return Stamped {
            time: None,
            text: line.into(),
        };
    };
    Stamped {
        time: js::date_parse(&m[1]),
        text: m[2].into(),
    }
}

fn level_of_str(v: &str) -> Option<Level> {
    let s = v.to_lowercase();
    if LV_ERROR.is_match(&s) {
        Some(Level::Error)
    } else if LV_WARN.is_match(&s) {
        Some(Level::Warn)
    } else if LV_INFO.is_match(&s) {
        Some(Level::Info)
    } else if LV_DEBUG.is_match(&s) {
        Some(Level::Debug)
    } else {
        None
    }
}

pub fn level_of(v: Option<&Value>) -> Option<Level> {
    match v? {
        Value::Number(n) => {
            let v = n.as_f64()?;
            Some(if v >= 50.0 {
                Level::Error
            } else if v >= 40.0 {
                Level::Warn
            } else if v >= 30.0 {
                Level::Info
            } else {
                Level::Debug
            })
        }
        Value::String(s) => level_of_str(s),
        _ => None,
    }
}

fn text_level(text: &str) -> Option<Level> {
    if let Some(kv) = KV_LEVEL.captures(text) {
        return level_of_str(&kv[1]);
    }
    let head = js::head(text, 80);
    let word = WORD_LEVEL
        .captures(&head)
        .or_else(|| BRACKET_LEVEL.captures(&head));
    if let Some(w) = word {
        return level_of_str(&w[1]);
    }
    if ERROR_HEAD.is_match(text) || TRACEBACK.is_match(text) {
        return Some(Level::Error);
    }
    None
}

fn flat(o: &Map<String, Value>, prefix: &str, out: &mut Vec<(String, String)>) {
    for (k, v) in o {
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            Value::Object(inner) if prefix.split('.').count() < 2 => flat(inner, &key, out),
            Value::String(s) => out.push((key, s.clone())),
            _ => out.push((key, js::stringify(v))),
        }
    }
}

fn empty(v: &Value) -> bool {
    v.is_null() || v.as_str() == Some("")
}

fn pick<'a>(o: &'a Map<String, Value>, keys: &[&'a str]) -> Option<(&'a str, &'a Value)> {
    keys.iter()
        .find_map(|k| o.get(*k).filter(|v| !empty(v)).map(|v| (*k, v)))
}

struct StackOf {
    stack: Vec<String>,
    msg: Option<String>,
    keys: Vec<String>,
}

fn stack_of(o: &Map<String, Value>) -> Option<StackOf> {
    let mut holders: Vec<(&str, &Map<String, Value>)> = vec![("", o)];
    for k in ["err", "error", "exception", "exc"] {
        if let Some(Value::Object(v)) = o.get(k) {
            holders.push((k, v));
        }
    }
    for (name, h) in holders {
        let Some((key, Value::String(s))) = pick(h, STACK_KEYS) else {
            continue;
        };
        if !s.contains('\n') {
            continue;
        }
        let mut lines: Vec<String> = s
            .split('\n')
            .filter(|l| !l.trim().is_empty())
            .map(Into::into)
            .collect();
        let first = if lines.first().is_some_and(|l| !is_frame(l)) {
            Some(lines.remove(0))
        } else {
            None
        };
        let msg = match pick(h, &["message", "msg"]) {
            Some((_, Value::String(m))) => Some(m.clone()),
            _ => first,
        };
        let keys = vec![if name.is_empty() {
            key.to_string()
        } else {
            name.to_string()
        }];
        return Some(StackOf {
            stack: lines,
            msg,
            keys,
        });
    }
    None
}

fn parse_json(text: &str, j: &Map<String, Value>) -> ParsedLine {
    let lv = pick(j, LEVEL_KEYS);
    let m = pick(j, MSG_KEYS);
    let t = pick(j, TIME_KEYS);
    let st = stack_of(j);
    let time = match t.map(|t| t.1) {
        Some(Value::Number(n)) => n.as_f64().map(|v| if v < 1e12 { v * 1000.0 } else { v }),
        Some(Value::String(s)) => js::date_parse(s),
        _ => None,
    };
    let mut skip: HashSet<&str> = ["pid", "hostname", "v"].into_iter().collect();
    for k in [lv, m, t].into_iter().flatten() {
        skip.insert(k.0);
    }
    if let Some(st) = &st {
        skip.extend(st.keys.iter().map(String::as_str));
    }
    let level = level_of(lv.map(|l| l.1)).or(if st.is_some() {
        Some(Level::Error)
    } else {
        None
    });
    let rest: Map<String, Value> = j
        .iter()
        .filter(|(k, _)| !skip.contains(k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut fields = Vec::new();
    flat(&rest, "", &mut fields);
    let msg = match m {
        Some((_, Value::String(s))) => s.clone(),
        _ => st.as_ref().and_then(|s| s.msg.clone()).unwrap_or_default(),
    };
    ParsedLine {
        time: time.filter(|t| t.is_finite()),
        level,
        msg,
        fields,
        json: Some(js::stringify_pretty(&Value::Object(j.clone()))),
        stack: st.map(|s| s.stack).unwrap_or_default(),
        raw: text.into(),
    }
}

pub fn parse_line(text: &str) -> ParsedLine {
    let trimmed = text.trim();
    if trimmed.starts_with('{')
        && trimmed.ends_with('}')
        && let Ok(Value::Object(j)) = serde_json::from_str::<Value>(trimmed)
    {
        return parse_json(text, &j);
    }
    ParsedLine {
        time: None,
        level: text_level(text),
        msg: text.into(),
        fields: logfmt(text),
        json: None,
        stack: Vec::new(),
        raw: text.into(),
    }
}

fn logfmt(text: &str) -> Vec<(String, String)> {
    let pairs: Vec<(String, String)> = LOGFMT
        .captures_iter(text)
        .map(|c| (c[1].to_string(), c[2].to_string()))
        .collect();
    if pairs.len() < 2 {
        return Vec::new();
    }
    pairs
        .into_iter()
        .map(|(k, v)| {
            let v = if v.starts_with('"') {
                v[1..v.len() - 1].replace("\\\"", "\"")
            } else {
                v
            };
            (k, v)
        })
        .filter(|(k, _)| !LOGFMT_SKIP.is_match(k))
        .collect()
}

fn is_frame(text: &str) -> bool {
    FRAME_AT.is_match(text)
        || FRAME_PY.is_match(text)
        || FRAME_PHP.is_match(text)
        || FRAME_MORE.is_match(text)
        || FRAME_CAUSED.is_match(text)
        || FRAME_GO.is_match(text)
        || FRAME_RUST.is_match(text)
        || FRAME_GOROUTINE.is_match(text)
}

pub fn group_logs<S: AsRef<str>>(lines: &[S], start_id: usize) -> Vec<LogEntry> {
    // An entry's id is the position of its first line, so ids stay stable when the buffer is regrouped.
    let mut out: Vec<LogEntry> = Vec::new();
    let mut traceback = false;
    for (i, line) in lines.iter().enumerate() {
        let line = line.as_ref();
        if line.trim().is_empty() {
            continue;
        }
        let Stamped { time, text } = split_timestamp(line);
        if let Some(prev) = out.last_mut() {
            if traceback {
                if LEADING_SPACE.is_match(&text) {
                    prev.raw.push('\n');
                    prev.raw.push_str(&text);
                    prev.stack.push(text);
                    continue;
                }
                traceback = false;
                if PY_ERROR.is_match(&text) {
                    prev.raw.push('\n');
                    prev.raw.push_str(&text);
                    prev.msg = text;
                    continue;
                }
            }
            if is_frame(&text) {
                prev.raw.push('\n');
                prev.raw.push_str(&text);
                prev.stack.push(text);
                if matches!(prev.level, None | Some(Level::Info) | Some(Level::Debug)) {
                    prev.level = Some(Level::Error);
                }
                continue;
            }
        }
        let p = parse_line(&text);
        if TRACEBACK.is_match(&text) {
            traceback = true;
        }
        out.push(LogEntry {
            id: start_id + i,
            time: p.time.or(time),
            level: p.level,
            msg: p.msg,
            fields: p.fields,
            json: p.json,
            stack: p.stack,
            raw: p.raw,
        });
    }
    out
}

fn num(s: &str) -> Option<u32> {
    s.parse().ok()
}

fn frame(file: &str, line: &str, col: Option<&str>, func: Option<&str>) -> Option<Frame> {
    Some(Frame {
        file: file.into(),
        line: num(line)?,
        col: col.filter(|c| !c.is_empty()).and_then(num),
        func: func
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(Into::into),
        ours: !NOT_OURS.is_match(file),
    })
}

pub fn frame_of(text: &str) -> Option<Frame> {
    let g = |c: &regex::Captures<'_>, i: usize| c.get(i).map(|m| m.as_str().to_string());
    if let Some(m) = AT.captures(text) {
        return frame(&m[2], &m[3], g(&m, 4).as_deref(), g(&m, 1).as_deref());
    }
    if let Some(m) = PY_FILE.captures(text) {
        return frame(&m[1], &m[2], None, g(&m, 3).as_deref());
    }
    if let Some(m) = PHP_FRAME.captures(text) {
        return frame(&m[1], &m[2], None, Some(&m[3]));
    }
    if let Some(m) = BARE_FRAME.captures(text) {
        return frame(&m[1], &m[2], g(&m, 3).as_deref(), None);
    }
    None
}

pub fn frames<S: AsRef<str>>(stack: &[S]) -> Vec<Frame> {
    stack.iter().filter_map(|s| frame_of(s.as_ref())).collect()
}

pub fn count_errors(entries: &[LogEntry]) -> usize {
    entries
        .iter()
        .filter(|e| e.level == Some(Level::Error))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn f(file: &str, line: u32, col: Option<u32>, func: Option<&str>, ours: bool) -> Frame {
        Frame {
            file: file.into(),
            line,
            col,
            func: func.map(Into::into),
            ours,
        }
    }

    #[test]
    fn splits_the_docker_timestamp() {
        assert_eq!(
            split_timestamp("2026-11-25T07:00:01.123456789Z hello"),
            Stamped {
                time: js::date_parse("2026-11-25T07:00:01.123Z"),
                text: "hello".into()
            }
        );
        assert!(
            split_timestamp("2026-11-25T07:00:01.123456789Z hello")
                .time
                .is_some()
        );
        assert_eq!(
            split_timestamp("plain"),
            Stamped {
                time: None,
                text: "plain".into()
            }
        );
    }

    #[test]
    fn reads_pino_and_structlog_json() {
        let p = parse_line(
            r#"{"level":50,"time":1764054000000,"pid":1,"hostname":"x","msg":"boom","req":{"method":"GET","url":"/v1"},"ms":12}"#,
        );
        assert_eq!(
            (p.level, p.msg.as_str(), p.time),
            (Some(Level::Error), "boom", Some(1_764_054_000_000.0))
        );
        assert_eq!(
            p.fields,
            vec![
                ("req.method".into(), "GET".into()),
                ("req.url".into(), "/v1".into()),
                ("ms".into(), "12".into())
            ]
        );
        let s = parse_line(
            r#"{"event":"started","level":"warning","timestamp":"2026-11-25T07:00:00Z"}"#,
        );
        assert_eq!((s.level, s.msg.as_str()), (Some(Level::Warn), "started"));
    }

    #[test]
    fn pulls_the_stack_out_of_a_json_error() {
        let line = json!({ "level": "error", "msg": "request failed", "err": { "type": "TypeError", "message": "x is undefined", "stack": "TypeError: x is undefined\n    at refill (/app/src/limits.ts:41:13)\n    at /app/node_modules/express/index.js:5:1" } });
        let p = parse_line(&line.to_string());
        assert_eq!(p.stack.len(), 2);
        assert!(!p.fields.iter().any(|(k, _)| k == "err.stack"));
        assert_eq!(
            frames(&p.stack),
            vec![
                f("/app/src/limits.ts", 41, Some(13), Some("refill"), true),
                f(
                    "/app/node_modules/express/index.js",
                    5,
                    Some(1),
                    None,
                    false
                )
            ]
        );
    }

    #[test]
    fn finds_levels_in_text_and_logfmt_lines() {
        assert_eq!(
            parse_line("[2026-11-25 07:00] WARN disk almost full").level,
            Some(Level::Warn)
        );
        let p = parse_line(r#"time=x level=error msg="db down" host=db retries=3"#);
        assert_eq!(p.level, Some(Level::Error));
        assert_eq!(
            p.fields,
            vec![("host".into(), "db".into()), ("retries".into(), "3".into())]
        );
        assert_eq!(parse_line("listening on :3000").level, None);
    }

    #[test]
    fn folds_node_and_python_stack_traces_into_the_entry_above() {
        let entries = group_logs(
            &[
                "2026-11-25T07:00:00Z server started",
                "2026-11-25T07:00:01Z TypeError: Cannot read properties of undefined (reading 'tokens')",
                "2026-11-25T07:00:01Z     at refill (/app/src/middleware/limits.ts:41:13)",
                "2026-11-25T07:00:01Z     at node:internal/process/task_queues:95:5",
                "2026-11-25T07:00:02Z Traceback (most recent call last):",
                r#"2026-11-25T07:00:02Z   File "/srv/app/views.py", line 12, in index"#,
                "2026-11-25T07:00:02Z     return 1 / 0",
                "2026-11-25T07:00:02Z ZeroDivisionError: division by zero",
                "2026-11-25T07:00:03Z next",
            ],
            0,
        );
        let got: Vec<(Option<Level>, &str, usize)> = entries
            .iter()
            .map(|e| (e.level, e.msg.as_str(), e.stack.len()))
            .collect();
        assert_eq!(
            got,
            vec![
                (None, "server started", 0),
                (
                    Some(Level::Error),
                    "TypeError: Cannot read properties of undefined (reading 'tokens')",
                    2
                ),
                (Some(Level::Error), "ZeroDivisionError: division by zero", 2),
                (None, "next", 0),
            ]
        );
        assert_eq!(
            frames(&entries[1].stack)
                .iter()
                .map(|f| f.ours)
                .collect::<Vec<_>>(),
            vec![true, false]
        );
        assert_eq!(
            frames(&entries[2].stack),
            vec![f("/srv/app/views.py", 12, None, Some("index"), true)]
        );
        assert_eq!(
            entries.iter().map(|e| e.id).collect::<Vec<_>>(),
            vec![0, 1, 4, 8]
        );
        assert_eq!(count_errors(&entries), 2);
    }

    #[test]
    fn counts_anonymous_functions_in_your_files_as_your_code() {
        let got: Vec<(String, bool)> = frames(&[
            "    at <anonymous> (/app/src/routes/usage.js:11:21)",
            "    at processTicksAndRejections (node:internal/process/task_queues:95:5)",
        ])
        .into_iter()
        .map(|f| (f.file, f.ours))
        .collect();
        assert_eq!(
            got,
            vec![
                ("/app/src/routes/usage.js".into(), true),
                ("node:internal/process/task_queues".into(), false)
            ]
        );
    }

    #[test]
    fn reads_php_and_go_frames() {
        assert_eq!(
            frames(&[
                "#0 /var/www/app/Http/Kernel.php(88): handle()",
                "\t/go/src/app/main.go:42 +0x1d"
            ]),
            vec![
                f(
                    "/var/www/app/Http/Kernel.php",
                    88,
                    None,
                    Some("handle()"),
                    true
                ),
                f("/go/src/app/main.go", 42, None, None, true)
            ]
        );
    }

    #[test]
    fn serializes_like_the_ts_types() {
        let e = &group_logs(&["boom"], 3)[0];
        assert_eq!(
            serde_json::to_value(e).ok(),
            Some(
                json!({ "id": 3, "time": null, "level": null, "msg": "boom", "fields": [], "json": null, "stack": [], "raw": "boom" })
            )
        );
        assert_eq!(
            serde_json::to_value(f("a.go", 1, None, None, true)).ok(),
            Some(json!({ "file": "a.go", "line": 1, "col": null, "fn": null, "ours": true }))
        );
    }
}
