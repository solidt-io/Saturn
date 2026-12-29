use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub type Stroke = Vec<[u16; 2]>;

#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Document {
    pub version: u64,
    pub html: String,
    pub css: String,
    pub purposes: BTreeMap<String, String>,
    pub strokes: Vec<Stroke>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Proposal {
    pub id: u64,
    pub session: String,
    pub version: u64,
}

impl Document {
    pub fn validate(&self) -> Result<(), String> {
        if self.strokes.len() > 500
            || self.strokes.iter().map(Vec::len).sum::<usize>() > 30_000
            || self
                .strokes
                .iter()
                .flatten()
                .any(|&[x, y]| x > 1200 || y > 800)
        {
            return Err("Invalid sketch or too many points".into());
        }
        if self.purposes.len() > 500
            || self
                .purposes
                .iter()
                .any(|(id, text)| id.trim().is_empty() || id.len() > 128 || text.len() > 4096)
        {
            return Err("Invalid element purpose".into());
        }
        if serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > 1_000_000 {
            return Err("Design exceeds 1 MB".into());
        }
        Ok(())
    }

    /// Keep disjoint edits. Sketch additions commute. Removing a stroke
    /// requires the original sketch, unless both writers made the same edit.
    pub fn merge(base: &Self, local: &Self, remote: &Self) -> Option<Self> {
        Self::reconcile(base, local, remote).ok()
    }

    /// The caller retains its original draft until all choices are resolved.
    /// No choice publishes, deletes a proposal or advances a shared revision.
    pub fn reconcile(base: &Self, local: &Self, remote: &Self) -> Result<Self, Box<Conflict>> {
        let mut fields = VecDeque::new();
        let html = select(
            &base.html,
            &local.html,
            &remote.html,
            || Field::Html,
            &mut fields,
        )
        .clone();
        let css = select(
            &base.css,
            &local.css,
            &remote.css,
            || Field::Css,
            &mut fields,
        )
        .clone();
        let keys = [base, local, remote]
            .into_iter()
            .flat_map(|doc| doc.purposes.keys())
            .collect::<BTreeSet<_>>();
        let mut purposes = BTreeMap::new();
        for key in keys {
            if let Some(value) = select(
                base.purposes.get(key),
                local.purposes.get(key),
                remote.purposes.get(key),
                || Field::Purpose(key.clone()),
                &mut fields,
            ) {
                purposes.insert(key.clone(), value.clone());
            }
        }
        let strokes = if base.strokes == local.strokes || local.strokes == remote.strokes {
            remote.strokes.clone()
        } else if remote.strokes == base.strokes {
            local.strokes.clone()
        } else if local.strokes.starts_with(&base.strokes)
            && remote.strokes.starts_with(&base.strokes)
        {
            let mut rows = remote.strokes.clone();
            rows.extend_from_slice(&local.strokes[base.strokes.len()..]);
            if rows.len() > 500 || rows.iter().map(Vec::len).sum::<usize>() > 30_000 {
                fields.push_back(Field::Sketch);
                local.strokes.clone()
            } else {
                rows
            }
        } else {
            fields.push_back(Field::Sketch);
            local.strokes.clone()
        };
        let mut candidate = Self {
            version: remote.version,
            html,
            css,
            purposes,
            strokes,
        };
        if candidate.validate().is_err() {
            // The individual documents can be valid but larger than the wire
            // budget when combined. Never silently truncate either side.
            fields.clear();
            fields.push_back(Field::Whole);
            candidate = local.clone();
            candidate.version = remote.version;
        }
        if fields.is_empty() {
            return Ok(candidate);
        }
        Err(Box::new(Conflict {
            fields,
            candidate,
            remote: remote.clone(),
            original: local.clone(),
        }))
    }
}

fn select<T: PartialEq>(
    base: T,
    local: T,
    saved: T,
    field: impl FnOnce() -> Field,
    pending: &mut VecDeque<Field>,
) -> T {
    if local == base {
        return saved;
    }
    if local != saved && saved != base {
        pending.push_back(field());
    }
    local
}

#[derive(Debug, PartialEq, Eq)]
enum Field {
    Html,
    Css,
    Purpose(String),
    Sketch,
    Whole,
}

#[derive(Debug)]
pub struct Conflict {
    fields: VecDeque<Field>,
    candidate: Document,
    remote: Document,
    original: Document,
}

pub struct Difference {
    pub name: String,
    pub local: String,
    pub published: String,
    pub revision: u64,
    pub remaining: usize,
}

impl Conflict {
    pub fn sketch_preview(&self, local: bool) -> Option<rune_ui::El> {
        if self.fields.front() != Some(&Field::Sketch) {
            return None;
        }
        let a = &self.candidate.strokes;
        let b = &self.remote.strokes;
        Some(if local {
            crate::ink::comparison(a, b)
        } else {
            crate::ink::comparison(b, a)
        })
    }

    /// Show a bounded excerpt near the actual difference. A shared long
    /// prefix should never make two distinct edits look identical.
    pub fn difference(&self) -> Difference {
        let local = &self.candidate;
        let saved = &self.remote;
        let (name, a, b) = match self.fields.front().expect("unresolved design") {
            Field::Html => text("HTML".into(), &local.html, &saved.html),
            Field::Css => text("CSS".into(), &local.css, &saved.css),
            Field::Purpose(id) => text(
                format!("Purpose of #{id}"),
                local.purposes.get(id).map_or("(deleted)", String::as_str),
                saved.purposes.get(id).map_or("(deleted)", String::as_str),
            ),
            Field::Sketch => {
                let changed = local
                    .strokes
                    .iter()
                    .zip(&saved.strokes)
                    .take_while(|(a, b)| a == b)
                    .count();
                let point = local
                    .strokes
                    .get(changed)
                    .zip(saved.strokes.get(changed))
                    .map(|(a, b)| a.iter().zip(b).take_while(|(x, y)| x == y).count())
                    .unwrap_or_default();
                let describe = |doc: &Document| {
                    format!(
                        "{} strokes · {} points · {}",
                        doc.strokes.len(),
                        doc.strokes.iter().map(Vec::len).sum::<usize>(),
                        doc.strokes
                            .get(changed)
                            .and_then(|row| row.get(point))
                            .map_or_else(
                                || format!("Stroke {} ends here", changed + 1),
                                |[x, y]| format!("Stroke {} at ({x}, {y})", changed + 1)
                            )
                    )
                };
                ("Sketch".into(), describe(local), describe(saved))
            }
            Field::Whole => {
                let describe = |doc: &Document| {
                    format!(
                        "{} elements with purposes · {} strokes · {} bytes",
                        doc.purposes.len(),
                        doc.strokes.len(),
                        serde_json::to_vec(doc).unwrap_or_default().len()
                    )
                };
                (
                    "The combined design exceeds a document limit".into(),
                    describe(local),
                    describe(saved),
                )
            }
        };
        Difference {
            name,
            local: a,
            published: b,
            revision: saved.version,
            remaining: self.fields.len(),
        }
    }

    /// Resolve one field, returning both the new base and the editable draft
    /// after the final choice. The saved version remains the revision guard.
    pub fn choose(mut self, keep_local: bool) -> Result<(Document, Document), Box<Self>> {
        let field = self.fields.pop_front().expect("unresolved design");
        let complete = field == Field::Whole;
        if !keep_local {
            match field {
                Field::Html => self.candidate.html = self.remote.html.clone(),
                Field::Css => self.candidate.css = self.remote.css.clone(),
                Field::Purpose(id) => {
                    if let Some(value) = self.remote.purposes.get(&id) {
                        self.candidate.purposes.insert(id, value.clone());
                    } else {
                        self.candidate.purposes.remove(&id);
                    }
                }
                Field::Sketch => self.candidate.strokes = self.remote.strokes.clone(),
                Field::Whole => self.candidate = self.remote.clone(),
            }
        }
        // Choosing a large published field alongside local edits can
        // exceed the wire budget even when both originals were valid.
        if self.fields.is_empty() && !complete && self.candidate.validate().is_err() {
            self.fields.push_back(Field::Whole);
            self.candidate = self.original.clone();
            self.candidate.version = self.remote.version;
        }
        if self.fields.is_empty() {
            Ok((self.remote, self.candidate))
        } else {
            Err(Box::new(self))
        }
    }
}

fn text(name: String, a: &str, b: &str) -> (String, String, String) {
    let prefix = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count();
    let excerpt = |s: &str| {
        if s.is_empty() {
            return "(empty)".to_owned();
        }
        let start = s.floor_char_boundary(prefix.saturating_sub(52));
        let end = s.floor_char_boundary((start + 256).min(s.len()));
        format!(
            "{}{}{}",
            if start > 0 { "…" } else { "" },
            &s[start..end],
            if end < s.len() { "…" } else { "" }
        )
    };
    (name, excerpt(a), excerpt(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interactive_merge_preserves_both_pens_and_ungrouped_edits() {
        let mut base = Document::default();
        base.purposes.insert("a".into(), "note".into());
        base.strokes.push(vec![[5, 5], [6, 6]]);
        let mut local = base.clone();
        let prefix = "Øst".repeat(90);
        local.html = format!("{prefix} local");
        local.purposes.remove("a");
        local.strokes.push(vec![[7, 7], [8, 8]]);
        let mut remote = base.clone();
        remote.version = 23;
        remote.css = "h1 {color:red}".into();
        remote.html = format!("{prefix} published");
        remote.purposes.insert("a".into(), "other".into());
        remote.strokes.push(vec![[9, 9], [10, 10]]);
        let one = Document::reconcile(&base, &local, &remote).unwrap_err();
        assert_eq!(one.difference().remaining, 2);
        assert!(one.difference().local.ends_with("local"));
        assert!(one.difference().published.ends_with("published"));
        let two = one.choose(true).unwrap_err();
        assert_eq!(two.difference().name, "Purpose of #a");
        let (version, final_doc) = two.choose(false).unwrap();
        assert_eq!(version, remote);
        assert_eq!(final_doc.version, 23);
        assert_eq!(final_doc.html, local.html);
        assert_eq!(final_doc.css, remote.css);
        assert_eq!(final_doc.purposes, remote.purposes);
        assert_eq!(final_doc.strokes.len(), 3);
        assert_eq!(final_doc.strokes[2], local.strokes[1]);
    }

    #[test]
    fn selecting_individually_valid_changes_cannot_silently_exceed_the_budget() {
        let local = Document {
            html: "short".into(),
            css: "a".repeat(600_000),
            ..Default::default()
        };
        let remote = Document {
            version: 2,
            html: "b".repeat(600_000),
            ..Default::default()
        };
        let conflict = Document::reconcile(&Document::default(), &local, &remote).unwrap_err();
        assert_eq!(conflict.difference().name, "HTML");
        let all = conflict.choose(false).unwrap_err();
        assert!(all.difference().name.contains("exceeds"));
        let (base, final_doc) = all.choose(true).unwrap();
        assert!(final_doc.validate().is_ok());
        assert_eq!(base, remote);
        assert_eq!(final_doc.html, local.html);
        assert_eq!(final_doc.css, local.css);
        assert_eq!(final_doc.version, remote.version);
    }

    #[test]
    fn large_sketch_merge_cannot_overflow_the_daemon_or_guess_an_undo() {
        let mut base = Document {
            version: 1,
            strokes: vec![vec![[1, 1]; 60]; 499],
            ..Document::default()
        };
        let mut a = base.clone();
        let mut b = base.clone();
        a.strokes.push(vec![[3, 3]; 60]);
        b.strokes.push(vec![[4, 4]; 60]);
        b.version = 2;
        assert!(a.validate().is_ok() && b.validate().is_ok());
        let conflict = Document::reconcile(&base, &a, &b).unwrap_err();
        assert_eq!(conflict.difference().name, "Sketch");
        assert_ne!(conflict.difference().local, conflict.difference().published);
        assert!(
            conflict.sketch_preview(true).is_some() && conflict.sketch_preview(false).is_some()
        );
        let (_, draft) = conflict.choose(true).unwrap();
        assert_eq!(draft.strokes, a.strokes);
        assert_eq!(draft.version, 2);
        base.strokes[0][0] = [0, 0];
        let before = base.clone();
        base.strokes.pop();
        assert!(Document::merge(&before, &base, &b).is_none());
    }
}
