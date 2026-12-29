//! Unsent text only. Route numbers can change across restarts. Two machines,
//! projects or chats with the same visible name must never share a draft.
use super::*;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MAX_DRAFTS: usize = 128;
const MAX_PROMPT: usize = 512 * 1024;
const MAX_TOTAL: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Target {
    // All keys are one-way, scoped to the endpoint URL + credential, machine
    // name, local project/session ID and creation timestamp.
    key: String,
    project: String,
    side: bool,
    chat: bool,
}

fn opaque(s: &State, machine: &str, id: &str, at: i64, kind: &str, parent: &str) -> Option<String> {
    let id = if machine.is_empty() {
        id
    } else {
        id.strip_prefix('@')?.split_once(':')?.1
    };
    let text = serde_json::to_vec(&(machine, kind, parent, id, at)).ok()?;
    match &s.client {
        Some(client) => client.draft_key(machine, &text),
        None if s.sample => Some(saturn_rune::package::digest(text)),
        _ => None,
    }
}

impl Target {
    pub(crate) fn scoped_id(&self) -> &str { &self.key }

    pub(super) fn dialog(s: &State, id: &str, side: &str) -> Option<Self> {
        let row = s.projects.iter().find(|r| r.id == id)?;
        let host = s.machine(&row.id);
        let project = opaque(s, host, id, row.created_at, "project", "")?;
        let key = if side.is_empty() {
            project.clone()
        } else {
            let session = s.sessions.iter().find(|r| {
                r.id == side && !r.archived && r.project_id == id && s.machine(&r.id) == host
            })?;
            opaque(s, host, side, session.created_at, "side", &project)?
        };
        Some(Self {
            key,
            project,
            side: !side.is_empty(),
            chat: false,
        })
    }

    pub(crate) fn chat(s: &State, row: &Session) -> Option<Self> {
        let host = s.machine(&row.id);
        let project = if host.is_empty() {
            row.project_id.as_str()
        } else {
            row.project_id.strip_prefix('@')?.split_once(':')?.1
        };
        let key = opaque(s, host, &row.id, row.created_at, "chat", project)?;
        Some(Self {
            key,
            project: String::new(),
            side: false,
            chat: true,
        })
    }

    fn valid(&self) -> bool {
        let hash = |k: &str| k.len() == 64 && k.bytes().all(|c| c.is_ascii_hexdigit());
        hash(&self.key)
            && if self.chat {
                self.project.is_empty() && !self.side
            } else {
                hash(&self.project) && (self.key != self.project) == self.side
            }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    target: Target,
    pub(crate) text: String,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    pub(crate) citations:Vec<crate::chat::conversation::Saved>,
    pub(crate) agent: String,
    pub(crate) model: String,
    pub(crate) plan: bool,
    pub(crate) reattach: bool,
    updated: u64,
}

impl Record {
    pub(crate) fn id(&self) -> &str {
        &self.target.key
    }
    fn size(&self) -> usize {
        self.text.len() + self.agent.len() + self.model.len()
            + self.citations.iter().map(|c|c.size()).sum::<usize>()
    }
    fn valid(&self) -> bool {
        self.target.valid()
            && self.text.len()+self.citations.iter().map(|c|c.text_size()).sum::<usize>() <= MAX_PROMPT
            && (!self.text.trim().is_empty() || !self.citations.is_empty())
            && (self.citations.is_empty() || (self.target.chat && crate::chat::conversation::valid(&self.citations)))
            && self.agent.len() <= 256
            && self.model.len() <= 1024
            && !self
                .agent
                .chars()
                .chain(self.model.chars())
                .any(char::is_control)
            && (!self.target.chat || (self.agent.is_empty() && self.model.is_empty() && !self.plan))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Store {
    version: u8,
    entries: BTreeMap<String, Record>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: 1,
            entries: BTreeMap::new(),
        }
    }
}

pub(crate) type Change = (String, Option<Record>);

impl Store {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(self.version == 1, "Unknown draft file version");
        ensure!(
            self.entries.len() <= MAX_DRAFTS
                && self.entries.values().map(Record::size).sum::<usize>() <= MAX_TOTAL,
            "Too many saved drafts"
        );
        ensure!(
            self.entries.iter().all(|(k, r)| k == r.id() && r.valid()),
            "Invalid draft"
        );
        Ok(())
    }

    pub(crate) fn apply(&mut self, change: Change) {
        match change {
            (id, Some(record)) => {
                self.entries.insert(id, record);
            }
            (id, None) => {
                self.entries.remove(&id);
            }
        }
    }

    fn get(&self, target: &Target) -> Option<&Record> {
        self.entries
            .get(&target.key)
            .filter(|r| r.target == *target)
    }

    fn delta(
        &self,
        target: &Target,
        text: &str,
        info: Option<&thread::Choice>,
        reattach: bool,
        citations:crate::chat::conversation::Pending<'_>,
    ) -> Option<Change> {
        let last = self.get(target);
        if text.trim().is_empty() && citations.is_empty() {
            return last.map(|_| (target.key.clone(), None));
        }
        let (agent, model, plan) = info.map_or(("", "", false), |d| {
            (d.agent.as_str(), d.model.text.as_str(), d.plan())
        });
        if last.is_some_and(|r| {
            r.text == text
                && r.agent == agent
                && r.model == model
                && r.plan == plan
                && r.reattach == reattach
                && citations.matches(&r.citations)
        }) {
            return None;
        }
        let updated = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        Some((
            target.key.clone(),
            Some(Record {
                target: target.clone(),
                text: text.into(),
                citations:citations.snapshot(),
                agent: agent.into(),
                model: model.into(),
                plan,
                reattach,
                updated,
            }),
        ))
    }
}

fn save(s: &mut State, change: Change) {
    if let (key, Some(record)) = &change {
        let entries = &s.ui.book.drafts.entries;
        if !record.valid()
            || (!entries.contains_key(key) && entries.len() >= MAX_DRAFTS)
            || record.size()
                + entries
                    .values()
                    .filter(|r| r.id() != key)
                    .map(Record::size)
                    .sum::<usize>()
                > MAX_TOTAL
        {
            s.notice = Some("Draft exceeds the recovery limit. Save a copy before closing.".into());
            return;
        }
    }
    s.ui.book.save_draft(change);
}

pub(crate) fn capture(s: &mut State) {
    let d = &s.ui.dialog;
    if let Some(target) = &d.target
        && let Some(change) = s.ui.book.drafts.delta(
            target,
            &d.body.text,
            Some(&d.choice),
            d.summary.is_some() || !d.files.items.is_empty() || d.reattach,
            Default::default(),
        )
    {
        save(s, change);
    }
    if let Some((target, text, reattach, citations)) = crate::chat::recovery_text(s)
        && let Some(change) = s.ui.book.drafts.delta(target, text, None, reattach, citations)
    {
        save(s, change);
    }
}

pub(crate) fn has_chat(s: &State, row: &Session) -> bool {
    !s.ui.book.drafts.entries.is_empty()
        && Target::chat(s, row).is_some_and(|key| recover(s, &key).is_some())
}

pub(crate) fn recover<'a>(s: &'a State, key: &Target) -> Option<&'a Record> {
    s.ui.book.drafts.get(key)
}

pub(crate) fn detached(s: &mut State, machine: &str) {
    if s.ui.dialog.host == machine && s.ui.dialog.target.is_some() {
        capture(s);
        let generation = s.ui.dialog.generation.wrapping_add(1);
        s.ui.dialog = Dialog {
            generation,
            ..Default::default()
        };
        s.notice =
            Some("The destination changed. Your draft stays on the original connection.".into());
    }
}

pub(crate) fn reset_profile(s: &mut State) {
    if s.ui.dialog.target.is_some() {
        let generation = s.ui.dialog.generation.wrapping_add(1);
        s.ui.dialog = Dialog {
            generation,
            ..Default::default()
        };
    }
    crate::chat::recover_profile(s);
}

pub(super) fn set_choice(choice: &mut thread::Choice, saved: &Record) {
    if !saved.agent.is_empty() {
        choice.agent = saved.agent.clone();
        choice.model = TextEdit::new(saved.model.clone());
    }
    choice.restore_plan(saved.plan);
}

pub(crate) struct Entry<'a> {
    pub row: &'a Record,
    pub project: &'a Project,
    pub side: Option<&'a Session>,
}

pub(crate) fn visible(s: &State) -> Vec<Entry<'_>> {
    let saved = &s.ui.book.drafts.entries;
    if !saved.values().any(|r| !r.target.chat) {
        return vec![];
    }
    let mut list = vec![];
    for project in &s.projects {
        let Some(target) = Target::dialog(s, &project.id, "") else {
            continue;
        };
        if let Some(row) = saved.get(&target.key).filter(|r| r.target == target) {
            list.push(Entry {
                row,
                project,
                side: None,
            });
        }
        if !saved
            .values()
            .any(|r| r.target.side && r.target.project == target.project)
        {
            continue;
        }
        for side in s
            .sessions
            .iter()
            .filter(|row| row.project_id == project.id && !row.archived)
        {
            if let Some(key) = opaque(
                s,
                s.machine(&project.id),
                &side.id,
                side.created_at,
                "side",
                &target.project,
            ) && let Some(row) = saved.get(&key).filter(|r| {
                r.target.side
                    && r.target.project == target.project
                    && s.machine(&project.id) == s.machine(&side.id)
            }) {
                list.push(Entry {
                    row,
                    project,
                    side: Some(side),
                });
            }
        }
    }
    list.sort_by_key(|r| std::cmp::Reverse(r.row.updated));
    list
}

pub(crate) fn open(s: &mut State, key: &str, tx: &mut Tx) {
    let Some(entry) = visible(s).into_iter().find(|r| r.row.id() == key) else {
        return;
    };
    if let Some(side) = entry.side {
        let id = side.id.clone();
        s.open(&id, tx);
        if s.active.as_deref() == Some(&id) {
            start(s, Kind::Side, "", tx);
        }
    } else {
        let id = entry.project.id.clone();
        start(s, Kind::Thread, &id, tx);
    }
}

pub(crate) fn discard(s: &mut State, key: &str) -> Option<Record> {
    if s.ui.dialog.visible() {
        return None;
    }
    let record = visible(s)
        .into_iter()
        .find(|r| r.row.id() == key)?
        .row
        .clone();
    save(s, (key.into(), None));
    Some(record)
}

pub(crate) fn undo(s: &mut State, record: Record) {
    if s.ui.dialog.visible() || s.ui.book.drafts.entries.contains_key(record.id()) {
        s.notice = Some("A new draft exists. Close it before undoing.".into());
    } else {
        save(s, (record.id().to_owned(), Some(record)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };
    fn sample() -> (State, Tx) {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        (s, tx)
    }

    #[test]
    fn private_window_drafts_survive_exit_and_reject_untrusted_sidecars() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, mut tx) = sample();
        let open = |profile: &str, name: &str| book::Book::open(dir.path(), profile, Some(name));
        s.ui.book = open("standard", "primary")?;
        start(&mut s, Kind::Thread, "saturn", &mut tx);
        s.ui.dialog.body = TextEdit::new("Draft from first process");
        s.ui.dialog.choice.restore_plan(true);
        s.ui.dialog.summary = Some(saturn_base::protocol::Attachment {
            kind: saturn_base::protocol::AttachmentKind::File,
            value: "/do/not/serialize".into(),
            label: "private".into(),
        });
        crate::chat::insert(&mut s, "Unsent message", &mut tx);
        capture(&mut s);
        // No close event is required. Dropping the writer also flushes queued changes.
        s.ui.book = Default::default();
        let path = fs::read_dir(dir.path().join("rune/workspaces"))?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.to_string_lossy().ends_with(".drafts.json"))
            .unwrap();
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o077, 0);
        let text = fs::read_to_string(&path)?;
        assert!(!text.contains("/do/not/serialize") && !text.contains("private"));
        assert!(open("minimal", "primary")?.drafts.entries.is_empty());
        assert!(open("standard", "secondary")?.drafts.entries.is_empty());
        s.ui.book = open("standard", "primary")?;
        reset_profile(&mut s);
        assert_eq!(visible(&s).len(), 1);
        assert_eq!(crate::chat::recovery_text(&s).unwrap().1, "Unsent message");
        start(&mut s, Kind::Thread, "saturn", &mut tx);
        assert_eq!(s.ui.dialog.body.text, "Draft from first process");
        assert!(s.ui.dialog.choice.plan() && s.ui.dialog.reattach && s.ui.dialog.summary.is_none());
        s.ui.book = Default::default();
        fs::remove_file(&path)?;
        let other = dir.path().join("other.json");
        fs::write(&other, &text)?;
        symlink(&other, &path)?;
        assert!(open("standard", "primary").is_err());
        assert_eq!(fs::read_to_string(&other)?, text);
        fs::remove_file(&path)?;
        let mut payload: Value = serde_json::from_str(&text)?;
        payload["entries"]
            .as_object_mut()
            .unwrap()
            .values_mut()
            .next()
            .unwrap()["run"] = json!("not a command");
        fs::write(&path, serde_json::to_string(&payload)?)?;
        assert!(open("standard", "primary").is_err());
        Ok(())
    }

    #[test]
    fn remote_ids_are_stable_across_slot_changes_and_bound_to_creation_time() {
        let (mut s, _) = sample();
        let project = s
            .projects
            .iter()
            .find(|p| p.id == "saturn")
            .unwrap()
            .clone();
        let session = s.active().unwrap().clone();
        let add = |s: &mut State, machine: &str, n: u64, age: i64| {
            let mut p = project.clone();
            p.id = format!("@{n}:saturn");
            p.created_at += age;
            let mut row = session.clone();
            row.id = format!("@{n}:0");
            row.created_at += age;
            row.project_id = p.id.clone();
            s.put_project(machine, p);
            s.put_session(machine, row.clone());
            (
                Target::dialog(s, &row.project_id, "").unwrap(),
                Target::dialog(s, &row.project_id, &row.id).unwrap(),
                Target::chat(s, &row).unwrap(),
            )
        };
        let first = add(&mut s, "Mars", 1, 0);
        assert_eq!(first, add(&mut s, "Mars", 8, 0));
        assert_ne!(first, add(&mut s, "Saturn", 9, 0));
        assert_ne!(first, add(&mut s, "Mars", 10, 1));
        assert_ne!(first.0, first.1);
        assert_ne!(first.1, first.2);
        assert_ne!(first.2, Target::chat(&s, &session).unwrap());
    }

    #[test]
    fn changing_the_destination_blocks_submit_and_undo_never_replaces_new_text() {
        let (mut s, mut tx) = sample();
        start(&mut s, Kind::Thread, "saturn", &mut tx);
        s.ui.dialog.body = TextEdit::new("First");
        close(&mut s, &mut tx);
        let key = visible(&s)[0].row.id().to_owned();
        let record = discard(&mut s, &key).unwrap();
        start(&mut s, Kind::Thread, "saturn", &mut tx);
        s.ui.dialog.body = TextEdit::new("Second");
        close(&mut s, &mut tx);
        undo(&mut s, record);
        assert_eq!(visible(&s)[0].row.text, "Second");
        open(&mut s, &key, &mut tx);
        let original = s.sequence;
        s.projects
            .iter_mut()
            .find(|p| p.id == "saturn")
            .unwrap()
            .created_at += 1;
        submit(&mut s, &mut tx);
        assert_eq!(s.sequence, original);
        assert!(
            s.ui.dialog
                .error
                .as_ref()
                .unwrap()
                .contains("destination changed")
        );
        assert!(visible(&s).is_empty());
    }
}
