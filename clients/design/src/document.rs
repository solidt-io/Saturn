use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub type Stroke = Vec<[u16; 2]>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ComponentKind {
    Button,
    Input,
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignComponent {
    pub id: String,
    pub kind: ComponentKind,
    pub text: String,
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Document {
    pub version: u64,
    pub html: String,
    pub css: String,
    pub purposes: BTreeMap<String, String>,
    pub strokes: Vec<Stroke>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<DesignComponent>,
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
        if self.components.len() > 100 {
            return Err("Too many visual components".into());
        }
        let mut ids = BTreeSet::new();
        for component in &self.components {
            let valid_id = !component.id.is_empty()
                && component.id.len() <= 128
                && component
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
            if !valid_id || !ids.insert(&component.id) {
                return Err("Visual component ids must be unique and url-safe".into());
            }
            if component.text.len() > 4096 {
                return Err("Visual component text is too long".into());
            }
            if component.w == 0
                || component.h == 0
                || u32::from(component.x) + u32::from(component.w) > 1200
                || u32::from(component.y) + u32::from(component.h) > 800
            {
                return Err("Visual component is outside the 1200 by 800 canvas".into());
            }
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
        let components = merge_components(&base.components, &local.components, &remote.components)
            .unwrap_or_else(|| {
                fields.push_back(Field::Components);
                local.components.clone()
            });
        let mut candidate = Self {
            version: remote.version,
            html,
            css,
            purposes,
            strokes,
            components,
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

fn merge_components(
    base: &[DesignComponent],
    local: &[DesignComponent],
    remote: &[DesignComponent],
) -> Option<Vec<DesignComponent>> {
    if base == local || local == remote {
        return Some(remote.to_vec());
    }
    if remote == base {
        return Some(local.to_vec());
    }
    let by_id = |components: &[DesignComponent]| {
        components
            .iter()
            .map(|component| (component.id.clone(), component.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    let base_by_id = by_id(base);
    let local_by_id = by_id(local);
    let remote_by_id = by_id(remote);
    if base_by_id.len() != base.len()
        || local_by_id.len() != local.len()
        || remote_by_id.len() != remote.len()
    {
        return None;
    }
    let ids = base_by_id
        .keys()
        .chain(local_by_id.keys())
        .chain(remote_by_id.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut merged = BTreeMap::new();
    for id in ids {
        let before = base_by_id.get(&id);
        let draft = local_by_id.get(&id);
        let saved = remote_by_id.get(&id);
        let value = if draft == before {
            saved.cloned()
        } else if saved == before || saved == draft {
            draft.cloned()
        } else {
            return None;
        };
        if let Some(value) = value {
            merged.insert(id, value);
        }
    }

    let base_ids = base
        .iter()
        .map(|component| component.id.clone())
        .collect::<Vec<_>>();
    let local_base_order = local
        .iter()
        .map(|component| component.id.clone())
        .filter(|id| base_ids.contains(id))
        .collect::<Vec<_>>();
    let remote_base_order = remote
        .iter()
        .map(|component| component.id.clone())
        .filter(|id| base_ids.contains(id))
        .collect::<Vec<_>>();
    let local_order_changed = local_base_order != base_ids;
    let remote_order_changed = remote_base_order != base_ids;
    if local_order_changed && remote_order_changed && local_base_order != remote_base_order {
        return None;
    }
    let prefer_local =
        local_order_changed && (!remote_order_changed || local_base_order == remote_base_order);
    let (preferred, secondary) = if prefer_local {
        (local, remote)
    } else {
        (remote, local)
    };
    let mut ordered = Vec::new();
    let mut seen = BTreeSet::new();
    for component in preferred.iter().chain(secondary.iter()) {
        if seen.contains(&component.id) {
            continue;
        }
        if let Some(value) = merged.get(&component.id) {
            ordered.push(value.clone());
            seen.insert(component.id.clone());
        }
    }
    Some(ordered)
}

#[derive(Debug, PartialEq, Eq)]
enum Field {
    Html,
    Css,
    Purpose(String),
    Sketch,
    Components,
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
            Field::Components => text(
                "Visual components".into(),
                &serde_json::to_string(&local.components).unwrap_or_default(),
                &serde_json::to_string(&saved.components).unwrap_or_default(),
            ),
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
                Field::Components => self.candidate.components = self.remote.components.clone(),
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

    #[test]
    fn visual_components_survive_serialization_and_merge_independently() {
        let component = DesignComponent {
            id: "submit".into(),
            kind: ComponentKind::Button,
            text: "Ship".into(),
            x: 80,
            y: 50,
            w: 240,
            h: 64,
        };
        let mut base = Document::default();
        base.components.push(component);
        let mut local = base.clone();
        local.components[0].text = "Local".into();
        let mut remote = base.clone();
        remote.version = 1;
        remote.css = "button { color: red }".into();
        let merged = Document::merge(&base, &local, &remote).unwrap();
        assert_eq!(merged.components[0].text, "Local");
        assert_eq!(merged.css, remote.css);
        let decoded: Document =
            serde_json::from_str(&serde_json::to_string(&merged).unwrap()).unwrap();
        assert_eq!(decoded, merged);
        let mut competing = remote.clone();
        competing.components[0].text = "Remote".into();
        assert!(Document::merge(&base, &local, &competing).is_none());
        let mut invalid = merged.clone();
        invalid.components.push(invalid.components[0].clone());
        assert!(invalid.validate().is_err());
    }

    #[test]
    fn visual_component_edits_merge_by_id() {
        let save = DesignComponent {
            id: "save".into(),
            kind: ComponentKind::Button,
            text: "Save".into(),
            x: 10,
            y: 20,
            w: 120,
            h: 40,
        };
        let label = DesignComponent {
            id: "label".into(),
            kind: ComponentKind::Text,
            text: "Label".into(),
            x: 200,
            y: 20,
            w: 120,
            h: 40,
        };
        let mut base = Document::default();
        base.components = vec![save.clone(), label.clone()];
        let mut local = base.clone();
        local.components[0].text = "Local".into();
        let mut remote = base.clone();
        remote.version = 1;
        remote.components[1].text = "Remote".into();
        let merged = Document::merge(&base, &local, &remote).unwrap();
        assert_eq!(merged.components[0].text, "Local");
        assert_eq!(merged.components[1].text, "Remote");

        let mut deleted = base.clone();
        deleted.components.remove(0);
        let merged = Document::merge(&base, &deleted, &remote).unwrap();
        assert_eq!(merged.components.len(), 1);
        assert_eq!(merged.components[0].id, "label");
        assert_eq!(merged.components[0].text, "Remote");

        let input = DesignComponent {
            id: "input".into(),
            kind: ComponentKind::Input,
            text: "Search".into(),
            x: 10,
            y: 100,
            w: 120,
            h: 40,
        };
        let other = DesignComponent {
            id: "other".into(),
            kind: ComponentKind::Text,
            text: "Other".into(),
            x: 200,
            y: 100,
            w: 120,
            h: 40,
        };
        let mut local_addition = base.clone();
        local_addition.components.push(input.clone());
        let mut remote_addition = base.clone();
        remote_addition.components.push(other.clone());
        let merged = Document::merge(&base, &local_addition, &remote_addition).unwrap();
        assert_eq!(merged.components, vec![save, label, other, input]);

        let mut competing = remote.clone();
        competing.components[0].text = "Competing".into();
        assert!(Document::merge(&base, &local, &competing).is_none());
    }
}
