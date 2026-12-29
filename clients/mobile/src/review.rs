//! Tablet design review. The paired machine owns revision ordering and
//! checks the expected version again when it commits a shared revision.
use super::{Connection, Machine, Page, State, Target, TextEdit, Workspace};
use rune_ui::{Drag, Phase, Tx};
use saturn_client::{ClientError, ClientResult};
use saturn_design::{Document, Preview, Proposal, Stroke};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;
mod sync;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Item {
    #[default]
    Live,
    Proposal(u64),
    Revision(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Publish,
    Dismiss,
    Discard,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Sketch,
    Purposes,
    Source,
    Agent,
}

#[derive(Default)]
pub struct Sheet {
    pub base: Document,
    pub doc: Document,
    pub conflict: bool,
    pub pending: Option<Box<saturn_design::Conflict>>,
    pub preview: Preview,
    pub element: TextEdit,
    pub purpose: TextEdit,
    pub purpose_filter: TextEdit,
    pub purpose_page: usize,
    pub editing: Option<String>,
}

impl Sheet {
    pub fn dirty(&self) -> bool {
        self.editing.is_some() || self.base != self.doc
    }

    fn from_read(base: Document, doc: Document, conflict: bool) -> Self {
        Self {
            preview: Preview::parse(&doc.html, &doc.css),
            base,
            doc,
            conflict,
            ..Self::default()
        }
    }

    pub fn edit(&mut self, key: &str) {
        let key = key.trim();
        if key.is_empty() || key.len() > 128 || self.editing.is_some() {
            return;
        }
        self.purpose = TextEdit::new(self.doc.purposes.get(key).map_or("", String::as_str));
        self.editing = Some(key.to_owned());
    }

    pub fn purpose_limit(&self) -> bool {
        self.doc.purposes.len() >= 500
            && !self.purpose.text.trim().is_empty()
            && self
                .editing
                .as_ref()
                .is_some_and(|key| !self.doc.purposes.contains_key(key))
    }

    pub fn update_purpose(&mut self) {
        if self.purpose_limit() || self.purpose.text.len() > 4096 {
            return;
        }
        let Some(key) = self.editing.take() else {
            return;
        };
        if self.purpose.text.trim().is_empty() {
            self.doc.purposes.remove(&key);
        } else {
            self.doc.purposes.insert(key, self.purpose.text.clone());
        }
        self.element = TextEdit::new("");
        self.purpose = TextEdit::new("");
    }
}

#[derive(Default)]
pub struct Review {
    pub project: String,
    owner: Option<Machine>,
    pub item: Item,
    pub history: Vec<u64>,
    pub proposals: Vec<Proposal>,
    pub sheet: Option<Sheet>,
    pub tool: Tool,
    pub confirm: Option<Action>,
    pub pen: Stroke,
    pub scale: f32,
    pub busy: bool,
    pub error: Option<String>,
    request: Option<Uuid>,
    sync: Option<Uuid>,
    next: Option<f64>,
    pub sync_error: Option<String>,
    cache: BTreeMap<(Machine, String), Sheet>,
}

impl Review {
    pub fn forget(&mut self, id: &str) {
        self.cache.retain(|(m, _), _| m.pairing != id);
        if self.owner.as_ref().is_some_and(|m| m.pairing == id) {
            let cache = std::mem::take(&mut self.cache);
            *self = Self {
                cache,
                ..Self::default()
            };
        }
    }

    fn stash(&mut self) {
        if let Some(sheet) = self.sheet.take()
            && self.item == Item::Live
            && sheet.dirty()
            && let Some(machine) = &self.owner
        {
            self.cache
                .insert((machine.clone(), self.project.clone()), sheet);
        }
    }

    pub fn undo(&mut self) {
        if self.busy || self.item != Item::Live || self.sheet.as_ref().is_some_and(|s| s.conflict) {
            return;
        }
        if let Some(sheet) = &mut self.sheet
            && sheet.doc.strokes.len() > sheet.base.strokes.len()
        {
            sheet.doc.strokes.pop();
            self.confirm = None;
        }
    }

    pub fn draw(s: &mut State, drag: &mut Drag, _: &mut Tx) {
        let board = &mut s.review;
        let Some(sheet) = &mut board.sheet else {
            return;
        };
        if board.busy
            || sheet.conflict
            || board.item != Item::Live
            || drag.cancelled
            || drag.w <= 0.
            || drag.h <= 0.
        {
            board.pen.clear();
            return;
        }
        let point = [
            (1200. * drag.x / drag.w).round().clamp(0., 1200.) as u16,
            (800. * drag.y / drag.h).round().clamp(0., 800.) as u16,
        ];
        if drag.phase == Phase::Down {
            board.confirm = None;
            board.pen = vec![point];
        } else if let Some(last) = board.pen.last() {
            if drag.phase == Phase::Move {
                if board.pen.len() < 30_000 && last != &point {
                    board.pen.push(point);
                }
            } else {
                let mut stroke = std::mem::take(&mut board.pen);
                stroke.push(point);
                if sheet.doc.strokes.len() >= 500
                    || sheet.doc.strokes.iter().map(Vec::len).sum::<usize>() + stroke.len() > 30_000
                {
                    board.error =
                        Some("Sketch limit reached. Undo a stroke before adding more.".into());
                } else {
                    sheet.doc.strokes.push(stroke);
                }
            }
        }
    }
}

struct Read {
    base: Document,
    selected: Document,
    conflict: bool,
    history: Vec<u64>,
    proposals: Vec<Proposal>,
}

async fn get<T: DeserializeOwned>(
    client: &Workspace,
    machine: &Machine,
    method: &'static str,
    params: Value,
) -> ClientResult<T> {
    let value = client.request(machine, method, params).await?;
    serde_json::from_value(value).map_err(|_| ClientError::Invalid("project design"))
}

fn validate(doc: &Document) -> ClientResult<()> {
    doc.validate()
        .map_err(|_| ClientError::Invalid("design limits"))
}

async fn read(
    client: Workspace,
    machine: Machine,
    project: String,
    item: Item,
) -> ClientResult<Read> {
    let params = json!({"projectId":project});
    let (base, history, proposals): (Document, Vec<u64>, Vec<Proposal>) = tokio::try_join!(
        get(&client, &machine, "design.read", params.clone()),
        get(&client, &machine, "design.history", params.clone()),
        get(&client, &machine, "design.proposals", params),
    )?;
    validate(&base)?;
    let mut conflict = false;
    let selected = match item {
        Item::Live => base.clone(),
        Item::Revision(revision) => {
            let revision_doc: Document = get(
                &client,
                &machine,
                "design.read",
                json!({"projectId":project,"revision":revision}),
            )
            .await?;
            if revision_doc.version != revision {
                return Err(ClientError::Stale);
            }
            revision_doc
        }
        Item::Proposal(id) => {
            let proposed: Document = get(
                &client,
                &machine,
                "design.preview",
                json!({"projectId":project,"proposal":id}),
            )
            .await?;
            validate(&proposed)?;
            if proposed.version == base.version {
                proposed
            } else {
                let original: Option<Document> = if proposed.version == 0 {
                    Some(Document::default())
                } else if proposed.version > base.version {
                    None
                } else {
                    get(
                        &client,
                        &machine,
                        "design.read",
                        json!({"projectId":project,"revision":proposed.version}),
                    )
                    .await
                    .ok()
                };
                let merged = original
                    .filter(|doc| doc.version == proposed.version && validate(doc).is_ok())
                    .and_then(|doc| Document::merge(&doc, &proposed, &base));
                conflict = merged.is_none();
                merged.unwrap_or(proposed)
            }
        }
    };
    validate(&selected)?;
    Ok(Read {
        base,
        selected,
        conflict,
        history,
        proposals,
    })
}

impl State {
    pub fn open_review(&mut self) {
        if self.review.busy {
            self.message = Some("Wait for the current design operation to finish.".into());
            return;
        }
        let Some(machine) = self.current() else {
            return;
        };
        let project = self
            .active()
            .and_then(|target| machine.sessions.get(&target.session))
            .map(|session| session.project_id.clone())
            .or_else(|| machine.projects.keys().next().cloned());
        let Some(project) = project else {
            self.message = Some("Choose a machine with a project first.".into());
            return;
        };
        self.page = Page::Review;
        self.review_load(project, Item::Live);
    }

    pub fn review_load(&mut self, project: String, item: Item) {
        let Some(machine) = self.machine.clone() else {
            return;
        };
        let (Some(client), Some(jobs)) = (self.owner(&machine), &self.jobs) else {
            return;
        };
        let board = &mut self.review;
        if board.busy {
            return;
        }
        board.stash();
        board.sync = None;
        board.next = None;
        board.sync_error = None;
        board.project = project.clone();
        board.owner = Some(machine.clone());
        board.confirm = None;
        board.error = None;
        board.pen.clear();
        board.item = item;
        board.tool = Tool::Sketch;
        board.proposals.clear();
        board.history.clear();
        if let Some(sheet) = board.cache.remove(&(machine.clone(), project.clone())) {
            board.tool = if sheet.editing.is_some() {
                Tool::Purposes
            } else {
                Tool::Sketch
            };
            board.item = Item::Live;
            board.sheet = Some(sheet);
            board.error = Some(
                "Review your local edits. Publish or discard them before opening another revision."
                    .into(),
            );
            return;
        }
        let request = Uuid::new_v4();
        board.request = Some(request);
        board.busy = true;
        jobs.run(read(client, machine, project, item), move |s, result| {
            let board = &mut s.review;
            if board.request != Some(request) {
                return;
            }
            board.busy = false;
            board.request = None;
            match result {
                Ok(data) => {
                    board.history = data.history;
                    board.proposals = data.proposals;
                    board.sheet = Some(Sheet::from_read(data.base, data.selected, data.conflict));
                }
                Err(error) => board.error = Some(error.to_string()),
            }
        });
    }

    pub fn refresh_review(&mut self) {
        let Some(machine) = self.machine.clone() else {
            return;
        };
        let (Some(client), Some(jobs)) = (self.owner(&machine), &self.jobs) else {
            return;
        };
        let board = &mut self.review;
        if board.busy
            || board.owner.as_ref() != Some(&machine)
            || board.sheet.as_ref().is_some_and(|s| s.pending.is_some())
        {
            return;
        }
        board.sync = None;
        board.next = None;
        let Some(sheet) = board
            .sheet
            .as_ref()
            .filter(|s| board.item == Item::Live && s.dirty())
        else {
            self.review_load(self.review.project.clone(), Item::Live);
            return;
        };
        if sheet.editing.is_some() {
            board.error = Some("Finish editing this purpose before refreshing.".into());
            return;
        }
        let request = Uuid::new_v4();
        board.request = Some(request);
        board.busy = true;
        board.error = None;
        board.confirm = None;
        jobs.run(
            read(client, machine, board.project.clone(), Item::Live),
            move |s, result| {
                let board = &mut s.review;
                if board.request != Some(request) {
                    return;
                }
                board.busy = false;
                board.request = None;
                let Some(sheet) = &mut board.sheet else {
                    return;
                };
                match result {
                    Ok(data) => {
                        board.history = data.history;
                        board.proposals = data.proposals;
                        board.sync_error = None;
                        sheet.synchronize(data.base);
                    }
                    Err(error) => board.error = Some(error.to_string()),
                }
            },
        );
    }

    pub fn review_apply(&mut self, action: Action) {
        let Some(machine) = self.machine.clone() else {
            return;
        };
        let (Some(client), Some(jobs)) = (self.owner(&machine), &self.jobs) else {
            return;
        };
        let online = self
            .current()
            .is_some_and(|m| m.connection == Connection::Ready);
        let board = &mut self.review;
        let Some(sheet) = &board.sheet else { return };
        if board.owner.as_ref() != Some(&machine)
            || board.busy
            || (action != Action::Discard && !online)
        {
            return;
        }
        if board.confirm != Some(action) {
            board.confirm = Some(action);
            return;
        }
        board.confirm = None;
        board.sync = None;
        board.next = None;
        let project = board.project.clone();
        if action == Action::Discard {
            // Discard only the local draft. Keep the last confirmed base
            // available offline, then check for a newer revision on reconnect.
            if board.item == Item::Live {
                let base = sheet.base.clone();
                board.sheet = Some(Sheet::from_read(base.clone(), base, false));
                board.error = None;
                board.pen.clear();
                board.tool = Tool::Sketch;
                board.next = Some(0.);
            }
            return;
        }
        let (method, params) = match action {
            Action::Publish => {
                if sheet.conflict
                    || sheet.editing.is_some()
                    || (board.item == Item::Live && !sheet.dirty())
                {
                    return;
                }
                if let Err(message) = sheet.doc.validate() {
                    board.error = Some(message);
                    return;
                }
                let doc = &sheet.doc;
                let mut params = json!({"projectId":project,"version":sheet.base.version,
                    "html":doc.html,"css":doc.css,"strokes":doc.strokes,"purposes":doc.purposes});
                if let Item::Proposal(id) = board.item {
                    params["proposal"] = json!(id);
                }
                ("design.save", params)
            }
            Action::Dismiss => {
                let Item::Proposal(id) = board.item else {
                    return;
                };
                (
                    "design.dismiss",
                    json!({"projectId":project, "proposal":id}),
                )
            }
            Action::Discard => return,
        };
        let request = Uuid::new_v4();
        board.request = Some(request);
        board.busy = true;
        board.error = None;
        let owner = machine.clone();
        jobs.run(
            async move {
                let value = client.request(&owner, method, params).await?;
                if method == "design.save" {
                    let document: Document = serde_json::from_value(value)
                        .map_err(|_| ClientError::Invalid("saved revision"))?;
                    validate(&document)?;
                    Ok(Some(document))
                } else if value == true {
                    Ok(None)
                } else {
                    Err(ClientError::Stale)
                }
            },
            move |s, result| {
                let board = &mut s.review;
                if board.request != Some(request) {
                    return;
                }
                board.busy = false;
                board.request = None;
                match result {
                    Ok(document) => {
                        board.sheet = document.map(|doc| Sheet::from_read(doc.clone(), doc, false));
                        board.item = Item::Live;
                        if s.machine.as_ref() == Some(&machine) && s.page == Page::Review {
                            s.review_load(project, Item::Live);
                        }
                    }
                    Err(error) => board.error = Some(error.to_string()),
                }
            },
        );
    }

    pub fn review_prompt(&mut self, target: Target) {
        let Some(sheet) = &self.review.sheet else {
            return;
        };
        if self.review.owner.as_ref() != Some(&target.machine)
            || sheet.dirty()
            || sheet.doc.version == 0
            || self.review.item != Item::Live
            || !self
                .current()
                .and_then(|m| m.sessions.get(&target.session))
                .is_some_and(|session| {
                    session.project_id == self.review.project && session.view == "chat"
                })
        {
            return;
        }
        let prompt = format!(
            "Review project design revision {} with its sketch and element purposes. Suggest changes with design.propose for review.",
            sheet.doc.version
        );
        self.open(target);
        let mut text = self.composer.text.clone();
        if !text.trim().is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&prompt);
        self.composer = TextEdit::new(text);
        self.draft_changed();
    }
}
