//! Board tasks as markdown files: frontmatter, a "# Title" heading, then free markdown whose checklist lines are the
//! subtasks. Saturn keeps every line it does not understand, so a file edited by hand or by an agent survives a save.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use saturn_base::protocol::{BoardStatus, Subtask};

use crate::settle::slug_max;

static CHECK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)([-*+]) \[([ xX])\] (.*)$").unwrap());
static MARK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*<!--\s*saturn\b(.*?)-->\s*$").unwrap());

#[derive(Clone, Debug, PartialEq)]
pub struct Doc {
    front: Vec<String>,
    pub title: String,
    pub body: String,
}

struct Check {
    line: usize,
    indent: String,
    bullet: String,
    done: bool,
    text: String,
    session: Option<String>,
    review: bool,
}

impl Check {
    fn render(&self) -> String {
        let mut attrs = Vec::new();
        if let Some(s) = &self.session {
            attrs.push(format!("session={s}"));
        }
        if self.review && !self.done {
            attrs.push("review".into());
        }
        let mark = if attrs.is_empty() {
            String::new()
        } else {
            format!(" <!-- saturn {} -->", attrs.join(" "))
        };
        let x = if self.done { "x" } else { " " };
        format!("{}{} [{x}] {}{mark}", self.indent, self.bullet, self.text)
    }
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Doc {
    pub fn new(title: &str) -> Self {
        Self {
            front: Vec::new(),
            title: one_line(title),
            body: String::new(),
        }
    }

    pub fn parse(text: &str, fallback_title: &str) -> Self {
        let text = text.replace("\r\n", "\n");
        let mut front = Vec::new();
        let mut rest = text.as_str();
        if let Some(after) = text.strip_prefix("---\n") {
            let end = after
                .find("\n---\n")
                .map(|i| (i, i + 5))
                .or_else(|| after.strip_suffix("\n---").map(|a| (a.len(), after.len())));
            if let Some((stop, next)) = end {
                front = after[..stop].lines().map(String::from).collect();
                rest = &after[next..];
            } else if after.starts_with("---") {
                rest = after.trim_start_matches("---");
            }
        }
        let rest = rest.trim_start_matches('\n');
        let (title, body) = match rest.split_once('\n') {
            Some((first, more)) if first.starts_with("# ") => (first[2..].trim().to_string(), more),
            None if rest.starts_with("# ") => (rest[2..].trim().to_string(), ""),
            _ => (fallback_title.to_string(), rest),
        };
        Self {
            front,
            title,
            body: body.trim_matches('\n').trim_end().to_string(),
        }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        if !self.front.is_empty() {
            out.push_str("---\n");
            for l in &self.front {
                out.push_str(l);
                out.push('\n');
            }
            out.push_str("---\n\n");
        }
        out.push_str(&format!("# {}\n", self.title));
        if !self.body.trim().is_empty() {
            out.push('\n');
            out.push_str(self.body.trim_end());
            out.push('\n');
        }
        out
    }

    fn key_line(&self, key: &str) -> Option<usize> {
        self.front.iter().position(|l| {
            l.split_once(':')
                .is_some_and(|(k, _)| k.trim() == key && !l.starts_with([' ', '\t']))
        })
    }

    /// The lines of a YAML block list under a key ("key:" then "  - a").
    fn block_len(&self, at: usize) -> usize {
        self.front[at + 1..]
            .iter()
            .take_while(|l| l.trim_start().starts_with("- ") && l.starts_with([' ', '\t']))
            .count()
    }

    pub fn get(&self, key: &str) -> Option<String> {
        let i = self.key_line(key)?;
        let v = self.front[i].split_once(':')?.1.trim();
        Some(unquote(v).to_string())
    }

    pub fn set(&mut self, key: &str, value: Option<&str>) {
        let line = value.map(|v| format!("{key}: {v}"));
        match (self.key_line(key), line) {
            (Some(i), Some(l)) => {
                let n = self.block_len(i);
                self.front.splice(i..=i + n, [l]);
            }
            (Some(i), None) => {
                let n = self.block_len(i);
                self.front.drain(i..=i + n);
            }
            (None, Some(l)) => self.front.push(l),
            (None, None) => {}
        }
    }

    pub fn get_list(&self, key: &str) -> Vec<String> {
        let Some(i) = self.key_line(key) else {
            return Vec::new();
        };
        let v = self.front[i]
            .split_once(':')
            .map(|x| x.1.trim())
            .unwrap_or("");
        let items: Vec<&str> = if v.is_empty() {
            self.front[i + 1..i + 1 + self.block_len(i)]
                .iter()
                .map(|l| l.trim_start()[2..].trim())
                .collect()
        } else {
            v.trim_start_matches('[')
                .trim_end_matches(']')
                .split(',')
                .collect()
        };
        items
            .into_iter()
            .map(|x| unquote(x.trim()).to_string())
            .filter(|x| !x.is_empty())
            .collect()
    }

    pub fn set_list(&mut self, key: &str, items: &[String]) {
        let items: Vec<String> = items
            .iter()
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect();
        if items.is_empty() {
            self.set(key, None);
        } else {
            self.set(key, Some(&format!("[{}]", items.join(", "))));
        }
    }

    pub fn status(&self) -> BoardStatus {
        self.get("status")
            .and_then(|s| BoardStatus::parse(&s))
            .unwrap_or_default()
    }

    pub fn set_status(&mut self, s: BoardStatus) {
        self.set("status", Some(s.as_str()));
    }

    fn checks(&self) -> Vec<Check> {
        let mut fenced = false;
        let mut out = Vec::new();
        for (i, l) in self.body.lines().enumerate() {
            if l.trim_start().starts_with("```") || l.trim_start().starts_with("~~~") {
                fenced = !fenced;
                continue;
            }
            if fenced {
                continue;
            }
            let Some(c) = CHECK.captures(l) else { continue };
            let rest = &c[4];
            let (text, attrs) = match MARK.captures(rest) {
                Some(m) => (
                    rest[..m.get(0).unwrap().start()].to_string(),
                    m[1].to_string(),
                ),
                None => (rest.to_string(), String::new()),
            };
            let mut session = None;
            let mut review = false;
            for a in attrs.split_whitespace() {
                if let Some(s) = a.strip_prefix("session=") {
                    session = Some(s.to_string()).filter(|s| !s.is_empty());
                } else if a == "review" {
                    review = true;
                }
            }
            let done = &c[3] != " ";
            out.push(Check {
                line: i,
                indent: c[1].to_string(),
                bullet: c[2].to_string(),
                done,
                text: text.trim_end().to_string(),
                session,
                review: review && !done,
            });
        }
        out
    }

    pub fn subtasks(&self) -> Vec<Subtask> {
        let lines = self.lines();
        self.checks()
            .into_iter()
            .enumerate()
            .map(|(index, c)| {
                let notes = lines[c.line + 1..Self::after(&lines, &c)]
                    .iter()
                    .filter_map(|l| l.trim_start().strip_prefix('>'))
                    .map(|l| l.trim().to_string())
                    .collect();
                Subtask {
                    index,
                    text: c.text,
                    done: c.done,
                    review: c.review,
                    session_id: c.session,
                    notes,
                }
            })
            .collect()
    }

    fn lines(&self) -> Vec<String> {
        self.body.lines().map(String::from).collect()
    }

    /// The line after a subtask and the notes indented under it.
    fn after(lines: &[String], c: &Check) -> usize {
        let deeper = |l: &String| {
            !l.trim().is_empty()
                && l.len() - l.trim_start().len() > c.indent.len()
                && !CHECK
                    .captures(l)
                    .is_some_and(|x| x[1].len() <= c.indent.len())
        };
        c.line + 1 + lines[c.line + 1..].iter().take_while(|l| deeper(l)).count()
    }

    pub fn edit_subtask(
        &mut self,
        index: usize,
        text: Option<&str>,
        done: Option<bool>,
        review: Option<bool>,
        session: Option<Option<&str>>,
    ) -> anyhow::Result<()> {
        let mut checks = self.checks();
        let Some(c) = checks.get_mut(index) else {
            anyhow::bail!("no subtask {index}; the task has {}", self.checks().len())
        };
        if let Some(t) = text.map(one_line).filter(|t| !t.is_empty()) {
            c.text = t;
        }
        if let Some(d) = done {
            c.done = d;
            if d {
                c.review = false;
            }
        }
        if let Some(r) = review {
            c.review = r && !c.done;
        }
        if let Some(s) = session {
            c.session = s.map(String::from);
        }
        let mut lines = self.lines();
        lines[c.line] = c.render();
        self.body = lines.join("\n");
        Ok(())
    }

    pub fn remove_subtask(&mut self, index: usize) -> anyhow::Result<()> {
        let checks = self.checks();
        let Some(c) = checks.get(index) else {
            anyhow::bail!("no subtask {index}")
        };
        let mut lines = self.lines();
        let end = Self::after(&lines, c);
        lines.drain(c.line..end);
        self.body = lines.join("\n");
        Ok(())
    }

    pub fn add_subtasks(&mut self, texts: &[String]) {
        let new: Vec<String> = texts
            .iter()
            .map(|t| one_line(t))
            .filter(|t| !t.is_empty())
            .map(|t| format!("- [ ] {t}"))
            .collect();
        if new.is_empty() {
            return;
        }
        let checks = self.checks();
        match checks.last() {
            Some(last) => {
                let mut lines = self.lines();
                let at = Self::after(&lines, last);
                let indented = new.into_iter().map(|l| format!("{}{l}", last.indent));
                lines.splice(at..at, indented);
                self.body = lines.join("\n");
            }
            None => {
                let head = if self.body.trim().is_empty() {
                    String::new()
                } else {
                    format!("{}\n\n", self.body.trim_end())
                };
                self.body = format!("{head}## Subtasks\n\n{}", new.join("\n"));
            }
        }
    }

    /// Adds a note under a subtask, as quoted lines indented beneath it.
    pub fn add_note(&mut self, index: usize, note: &str) -> anyhow::Result<()> {
        let note = note.trim();
        if note.is_empty() {
            return Ok(());
        }
        let checks = self.checks();
        let Some(c) = checks.get(index) else {
            anyhow::bail!("no subtask {index}")
        };
        let mut lines = self.lines();
        let at = Self::after(&lines, c);
        let pad = format!("{}  ", c.indent);
        let quoted = note.lines().map(|l| format!("{pad}> {}", l.trim_end()));
        lines.splice(at..at, quoted);
        self.body = lines.join("\n");
        Ok(())
    }

    /// Adds a note at the end of the task, under a "## Notes" heading.
    pub fn add_task_note(&mut self, note: &str) {
        let note = note.trim();
        if note.is_empty() {
            return;
        }
        let body = self.body.trim_end();
        self.body = if body.lines().any(|l| l.trim() == "## Notes") {
            format!("{body}\n\n{note}")
        } else if body.is_empty() {
            format!("## Notes\n\n{note}")
        } else {
            format!("{body}\n\n## Notes\n\n{note}")
        };
    }
}

fn unquote(v: &str) -> &str {
    let v = v.trim();
    for q in ['"', '\''] {
        if let Some(x) = v.strip_prefix(q).and_then(|x| x.strip_suffix(q)) {
            return x;
        }
    }
    v
}

/// A file name for a title: ascii, with the Danish letters spelled out rather than dropped.
pub fn task_id(title: &str) -> String {
    let spelled: String = title
        .chars()
        .map(|c| match c {
            'æ' => "ae".to_string(),
            'Æ' => "Ae".into(),
            'ø' => "oe".into(),
            'Ø' => "Oe".into(),
            'å' => "aa".into(),
            'Å' => "Aa".into(),
            c => c.to_string(),
        })
        .collect();
    let id = slug_max(&spelled, 48);
    if id == "session" && !spelled.to_lowercase().contains("session") {
        "task".into()
    } else {
        id
    }
}

pub fn tasks_dir(project_dir: &str) -> PathBuf {
    Path::new(project_dir).join("tasks")
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        && !id.starts_with('.')
}

/// A file name in dir that no task uses yet.
pub fn new_id(dir: &Path, title: &str) -> String {
    let base = task_id(title);
    let mut id = base.clone();
    let mut n = 2;
    while dir.join(format!("{id}.md")).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

pub struct Loaded {
    pub id: String,
    pub doc: Doc,
    pub path: PathBuf,
    pub modified: i64,
}

pub fn load_one(dir: &Path, id: &str) -> anyhow::Result<Loaded> {
    if !valid_id(id) {
        anyhow::bail!("{id:?} is not a task id");
    }
    let path = dir.join(format!("{id}.md"));
    let text = std::fs::read_to_string(&path).map_err(|_| anyhow::anyhow!("no task {id}"))?;
    let modified = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Ok(Loaded {
        id: id.into(),
        doc: Doc::parse(&text, id),
        path,
        modified,
    })
}

pub fn load_all(dir: &Path) -> Vec<Loaded> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".md").map(String::from)
        })
        .filter(|id| valid_id(id))
        .collect();
    ids.sort();
    ids.iter().filter_map(|id| load_one(dir, id).ok()).collect()
}

/// Writes through a temporary file, so a reader never sees half a task.
pub fn save(path: &Path, doc: &Doc) -> anyhow::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("md.tmp");
    std::fs::write(&tmp, doc.render())?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "---\nstatus: doing\nblocked_by: [dinero/api-keys, setup]\nowner: magnus\n---\n\n# Terminal provider\n\nSome context.\n\n```\n- [ ] not a subtask\n```\n\n## Subtasks\n\n- [x] Look at xterm\n- [ ] PTY adapter <!-- saturn session=abc123 review -->\n  > it works\n- [ ] Tests\n";

    #[test]
    fn reads_frontmatter_title_and_subtasks() {
        let d = Doc::parse(FILE, "x");
        assert_eq!(d.title, "Terminal provider");
        assert_eq!(d.status(), BoardStatus::Doing);
        assert_eq!(d.get_list("blocked_by"), vec!["dinero/api-keys", "setup"]);
        assert_eq!(d.get("owner").as_deref(), Some("magnus"));
        let s = d.subtasks();
        assert_eq!(s.len(), 3);
        assert!(s[0].done && !s[0].review);
        assert_eq!(s[1].text, "PTY adapter");
        assert_eq!(s[1].session_id.as_deref(), Some("abc123"));
        assert!(s[1].review);
        assert_eq!(s[1].notes, ["it works"]);
        assert!(s[2].notes.is_empty());
        assert_eq!(Doc::parse(&d.render(), "x"), d);
        assert_eq!(d.render(), FILE);
    }

    #[test]
    fn reads_files_written_by_hand() {
        let d = Doc::parse("Just notes\n- [ ] one", "fallback");
        assert_eq!(d.title, "fallback");
        assert_eq!(d.status(), BoardStatus::Backlog);
        assert_eq!(d.subtasks().len(), 1);
        let d = Doc::parse("---\nblocked_by:\n  - a\n  - \"b\"\n---\n# T", "f");
        assert_eq!(d.get_list("blocked_by"), vec!["a", "b"]);
        let mut d = d;
        d.set_list("blocked_by", &["c".into()]);
        assert_eq!(d.render(), "---\nblocked_by: [c]\n---\n\n# T\n");
        d.set_list("blocked_by", &[]);
        assert_eq!(d.render(), "# T\n");
    }

    #[test]
    fn edits_subtasks_in_place() {
        let mut d = Doc::parse(FILE, "x");
        d.edit_subtask(2, None, None, None, Some(Some("s9")))
            .unwrap();
        d.edit_subtask(1, None, Some(true), None, None).unwrap();
        d.add_note(2, "done, see PR").unwrap();
        d.add_subtasks(&["Docs".into(), "  ".into()]);
        let s = d.subtasks();
        assert!(s[1].done && !s[1].review);
        assert_eq!(s[2].session_id.as_deref(), Some("s9"));
        assert_eq!(s[3].text, "Docs");
        assert!(d.body.ends_with(
            "- [x] PTY adapter <!-- saturn session=abc123 -->\n  > it works\n- [ ] Tests <!-- saturn session=s9 -->\n  > done, see PR\n- [ ] Docs"
        ));
        d.remove_subtask(1).unwrap();
        assert!(!d.body.contains("it works"));
        assert!(d.edit_subtask(9, None, Some(true), None, None).is_err());
    }

    #[test]
    fn starts_a_subtask_list_when_there_is_none() {
        let mut d = Doc::new("New  thing");
        d.body = "Why.".into();
        d.add_subtasks(&["a".into()]);
        assert_eq!(
            d.render(),
            "# New thing\n\nWhy.\n\n## Subtasks\n\n- [ ] a\n"
        );
        d.add_task_note("agent: done");
        assert!(d.render().ends_with("## Notes\n\nagent: done\n"));
    }

    #[test]
    fn names_files_after_titles() {
        assert_eq!(
            task_id("Dinero-adgang på plads før vi går videre"),
            "dinero-adgang-paa-plads-foer-vi-gaar-videre"
        );
        assert_eq!(task_id("!!!"), "task");
        assert!(valid_id("a-b_1") && !valid_id("../x") && !valid_id(""));
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("x.md"), "# X").unwrap();
        assert_eq!(new_id(dir.path(), "X"), "x-2");
        save(&dir.path().join("y.md"), &Doc::new("Y")).unwrap();
        let all = load_all(dir.path());
        assert_eq!(
            all.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
            ["x", "y"]
        );
        assert_eq!(all[1].doc.title, "Y");
    }
}
