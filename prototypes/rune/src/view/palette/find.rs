//! The finder exposes typed destinations, never executable strings derived
//! from a path, remote message, document name or third-party control label.
use super::*;
use repository::Checkout;
use saturn_base::protocol::BoardTask;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Source {
    #[default]
    Commands,
    All,
    Projects,
    Threads,
    Tasks,
    Docs,
    Files,
    Controls,
}

enum Target {
    Control(String),
    Task(String, String),
    Doc(String, u64),
    File(String),
}

struct ResultRow {
    group: &'static str,
    title: String,
    hint: String,
    haystack: String,
    target: Target,
}

#[derive(Default)]
pub(super) struct Index {
    source: Source,
    ticket: u64,
    checkout: Option<Checkout>,
    rows: Vec<ResultRow>,
    pending: usize,
    unavailable: std::collections::BTreeSet<&'static str>,
}

impl Index {
    pub(super) fn commands(&self) -> bool {
        self.source == Source::Commands
    }

    pub(super) fn can_copy_id(&self, text: &str) -> bool {
        self.source == Source::Controls || self.command_query(text).is_some()
    }

    /// Only the global finder can switch to commands. Files and document
    /// titles can look like commands, so a plain query stays a destination.
    pub(super) fn command_query<'a>(&self, text: &'a str) -> Option<&'a str> {
        if self.source != Source::All {
            return None;
        }
        text.trim_start().strip_prefix('>').map(str::trim)
    }

    pub(super) fn status(&self) -> Option<String> {
        if self.pending > 0 {
            return Some("Searching…".into());
        }
        if self.source == Source::Files && self.checkout.is_none() {
            return Some("Open a thread to search files in its checkout.".into());
        }
        if self.unavailable.is_empty() {
            return None;
        }
        Some(format!(
            "Unavailable · {}",
            self.unavailable
                .iter()
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }

    pub(super) fn placeholder(&self) -> &'static str {
        match self.source {
            Source::Commands => "Search threads and commands…",
            Source::All => "Find projects, threads, tasks, docs or files · > for commands",
            Source::Controls => "Find a control · Enter to focus",
            Source::Files => "Find a file in this checkout…",
            Source::Tasks => "Find a private task across projects…",
            Source::Docs => "Find a document in this project or the general library…",
            Source::Threads => "Search threads and history…",
            Source::Projects => "Find a project…",
        }
    }

    pub(super) fn accepts(&self, group: &str) -> bool {
        match self.source {
            Source::Commands => true,
            Source::All => matches!(group, "Projects" | "Threads"),
            Source::Projects => group == "Projects",
            Source::Threads => matches!(group, "Threads" | "Settled" | "Archived"),
            _ => false,
        }
    }

    pub(super) fn transcripts(&self) -> bool {
        matches!(self.source, Source::Commands | Source::Threads)
    }

    fn push(&mut self, group: &'static str, title: &str, hint: &str, target: Target) {
        let title = title.trim();
        if title.is_empty() {
            return;
        }
        self.rows.push(ResultRow {
            group,
            title: title.into(),
            hint: hint.into(),
            haystack: format!("{title} {hint}").to_lowercase(),
            target,
        });
    }

    pub(super) fn append(&self, items: &mut Vec<Choice>, q: &str) {
        if self.rows.is_empty() {
            return;
        }
        let terms: Vec<_> = q.split_whitespace().collect();
        let rank = |row: &ResultRow| {
            if q.is_empty() {
                return Some(1usize);
            }
            if let Some(i) = row.haystack.find(q) {
                return Some(500usize.saturating_sub(i).max(100));
            }
            let mut distance = 0;
            for term in &terms {
                let mut chars = row.haystack.chars();
                for ch in term.chars() {
                    distance += chars.position(|c| c == ch)?;
                }
            }
            Some(85usize.saturating_sub(distance).max(1))
        };
        // Rank borrowed rows first. A large checkout should never allocate a
        // new path or command per matching file on every animation frame.
        let mut hits = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| Some((std::cmp::Reverse(rank(r)?), i)));
        let mut top: Vec<_> = if q.is_empty() {
            hits.by_ref().take(128).collect()
        } else {
            hits.collect()
        };
        if top.len() > 128 {
            top.select_nth_unstable(128);
            top.truncate(128);
        }
        top.sort_unstable();
        for (std::cmp::Reverse(rank), i) in top {
            let r = &self.rows[i];
            items.push(Choice {
                group: r.group,
                title: r.title.clone(),
                hint: r.hint.clone(),
                rank,
                action: format!("result:{i}"),
            });
        }
    }
}

fn current(s: &mut State, ticket: u64) -> Option<&mut Index> {
    let p = &mut s.ui.palette;
    (p.open && p.index.ticket == ticket).then_some(&mut p.index)
}

pub(crate) fn open(s: &mut State, action: &str, tx: &mut Tx) {
    if components::disabled(s, "palette") {
        s.notice = Some("The active layout hides the palette.".into());
        return;
    }
    let source = match action {
        "find.projects" => Source::Projects,
        "find.threads" => Source::Threads,
        "find.files" => Source::Files,
        "find.tasks" => Source::Tasks,
        "find.docs" => Source::Docs,
        "nav.controls" => Source::Controls,
        "find.all" => Source::All,
        _ => return,
    };
    let ticket = s.ui.palette.revision.wrapping_add(1);
    s.commands.navigation.before_palette = Some(commands::navigation_area(s, tx));
    s.ui.palette = Palette {
        open: true,
        revision: ticket,
        index: Index {
            source,
            ticket,
            checkout: Checkout::active(s),
            ..Default::default()
        },
        ..Default::default()
    };
    tx.focus_when_shown("palette-search", false);
    if source == Source::Controls {
        tx.read_elements(move |s: &mut State, els, _| {
            let Some(index) = current(s, ticket) else {
                return;
            };
            let mut seen = HashSet::new();
            for e in els
                .iter()
                .filter(|e| e.focusable && !e.disabled && !e.inert && !e.exiting)
            {
                let Some(key) = e.key.as_ref().filter(|k| !k.is_empty()) else {
                    continue;
                };
                if !seen.insert(key) {
                    continue;
                }
                // Never index text inside inputs, source buffers or terminals.
                let label = e
                    .label
                    .as_deref()
                    .filter(|l| !l.trim().is_empty())
                    .unwrap_or(key);
                let action = format!("focus:{key}");
                let hint = if saturn_rune::commands::focus_key(&action).is_some() {
                    &action
                } else {
                    key
                };
                index.push("Controls", label, hint, Target::Control(key.clone()));
            }
        });
    }
    if pages::native_tasks(s) && matches!(source, Source::All | Source::Tasks) {
        s.ui.palette.index.pending += 1;
        pages::find_data(s, "board.list", json!({}), tx, move |s, reply| {
            let Some(idx) = current(s, ticket) else {
                return;
            };
            idx.pending -= 1;
            let Some(rows) = reply
                .ok()
                .and_then(|v| serde_json::from_value::<Vec<BoardTask>>(v).ok())
            else {
                idx.unavailable.insert("tasks");
                return;
            };
            for r in rows {
                let hint = format!("{} · {}", r.ref_, r.column.as_str());
                idx.push("Tasks", &r.title, &hint, Target::Task(r.project_id, r.ref_));
            }
        });
    }
    if pages::native_tasks(s) && matches!(source, Source::All | Source::Docs) {
        let project = pages::find_in(s);
        for id in std::iter::once(String::new()).chain((!project.is_empty()).then_some(project)) {
            let scope = if id.is_empty() {
                "general".into()
            } else {
                format!("project:{id}")
            };
            let params = json!({"project":scope,"request":{"action":"list"}});
            s.ui.palette.index.pending += 1;
            pages::find_data(s, "board.docs", params, tx, move |s, reply| {
                let Some(idx) = current(s, ticket) else {
                    return;
                };
                idx.pending -= 1;
                let Some(entries) = reply.as_ref().ok().and_then(|v| v["pages"].as_array()) else {
                    idx.unavailable.insert("documents");
                    return;
                };
                for entry in entries {
                    let (Some(key), Some(title)) = (entry["id"].as_u64(), entry["title"].as_str())
                    else {
                        continue;
                    };
                    idx.push("Documents", title, &scope, Target::Doc(id.clone(), key));
                }
            });
        }
    }
    if matches!(source, Source::Files | Source::All)
        && let Some(checkout) = s.ui.palette.index.checkout.clone()
    {
        let id = checkout.session;
        let host = checkout.machine;
        s.ui.palette.index.pending += 1;
        s.request(
            &host,
            "composer.paths",
            json!({"sessionId":id,"path":""}),
            move |s, reply, _| {
                let Some(index) = current(s, ticket) else {
                    return;
                };
                index.pending -= 1;
                if let Ok(Value::Array(rows)) = reply {
                    for file in rows.iter().filter(|r| r["directory"] == false).take(26000) {
                        if let Some(path) = file["name"].as_str() {
                            index.push("Files", path, "Checkout", Target::File(path.into()));
                        }
                    }
                } else {
                    index.unavailable.insert("files");
                }
            },
        );
    }
    tx.request_poll();
}

pub(super) fn choose(s: &mut State, i: usize, tx: &mut Tx) {
    if i >= s.ui.palette.index.rows.len() {
        return;
    }
    let item = s.ui.palette.index.rows.swap_remove(i);
    let checkout = s.ui.palette.index.checkout.take();
    close(s, tx);
    match item.target {
        Target::Control(key) => tx.focus_and_reveal(key, true),
        Target::File(path) => {
            if checkout.is_none() || Checkout::active(s) != checkout {
                s.notice = Some("The checkout changed. Search again.".into());
            } else {
                editor::open_at(s, path, 1, tx);
            }
        }
        Target::Task(project, id) => pages::open_result(s, &project, Some(id), None, tx),
        Target::Doc(id, key) => pages::open_result(s, &id, None, Some(key), tx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finding_a_command_shaped_file_returns_only_a_file_destination() {
        let mut index = Index {
            source: Source::Files,
            ..Default::default()
        };
        index.push(
            "Files",
            "session.stop",
            "Checkout",
            Target::File("session.stop".into()),
        );
        let mut rows = Vec::new();
        index.append(&mut rows, "ssnstp");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action, "result:0");
        assert!(matches!(&index.rows[0].target,Target::File(path) if path=="session.stop"));
        assert!(!index.accepts("Commands"));
        assert!(!index.transcripts());
    }

    #[test]
    fn results_are_ranked_before_truncation_and_ids_retain_their_scope() {
        let mut index = Index {
            source: Source::Docs,
            ..Default::default()
        };
        for i in 0..180 {
            index.push(
                "Documents",
                &format!("Pitch {i}"),
                "team",
                Target::Doc("team".into(), i),
            );
        }
        index.push(
            "Documents",
            "Årsmøde",
            "other",
            Target::Doc("other".into(), 1),
        );
        let mut rows = Vec::new();
        index.append(&mut rows, "");
        assert_eq!(rows.len(), 128);
        rows.clear();
        index.append(&mut rows, "årmd");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action, "result:180");
        assert!(matches!(&index.rows[180].target,Target::Doc(s,1) if s=="other"));
    }
}
