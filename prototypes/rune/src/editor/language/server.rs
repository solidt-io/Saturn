//! Document lifetimes and request identity belong to the owning session.
//! One LSP transport may cover several open buffers in that checkout.
use super::*;
use client::{Client, Update, notice};
use std::collections::BTreeMap;

pub struct Open {
    pub uri: String,
    pub document: u64,
    pub version: u64,
    pub server_version: u64,
    end: Value,
}

struct Pending {
    id: u64,
    kind: Method,
    model: u64,
    selection: (usize, usize),
    version: u64,
    expires: f64,
}

pub struct Server {
    client: Client,
    initialized: bool,
    incremental: bool,
    include_saved_text: bool,
    sequence: u64,
    pub open: BTreeMap<String, Open>,
    pending: Option<Pending>,
    due: Option<f64>,
    watched: Option<(u64, u64)>,
}

impl Server {
    pub fn start(launch: Launch, wake: Waker) -> Result<Self> {
        Ok(Self {
            client: Client::start(launch, wake)?,
            initialized: false,
            incremental: false,
            include_saved_text: false,
            sequence: 0,
            open: BTreeMap::new(),
            pending: None,
            due: None,
            watched: None,
        })
    }

    pub fn launch(&self) -> &Launch {
        &self.client.launch
    }

    pub fn status(&self) -> String {
        let name = self.launch().provider.program;
        if !self.initialized {
            format!("Starting {name}…")
        } else if self.pending.is_some() {
            format!("{name} · working")
        } else {
            name.into()
        }
    }

    pub fn supports(&self, b: &Buffer) -> bool {
        Provider::for_path(&b.path).is_some_and(|p| p.program == self.launch().provider.program)
    }

    fn next_id(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }

    fn close(&mut self, path: &str) -> Result<()> {
        if let Some(old) = self.open.remove(path) {
            self.client.send(notice(
                "textDocument/didClose",
                json!({"textDocument":{"uri":old.uri}}),
            ))?;
        }
        Ok(())
    }

    pub fn sync(&mut self, b: &Buffer) -> Result<()> {
        ensure!(self.initialized, "Language server is starting");
        ensure!(
            self.supports(b),
            "The language server does not handle this file"
        );
        ensure!(
            b.text.text.len() <= saturn_rune::editor::MAX_DOCUMENT,
            "Only files up to 2 MiB can be sent to a language server"
        );
        if self
            .open
            .get(&b.path)
            .is_some_and(|entry| entry.document != b.doc.id)
        {
            self.close(&b.path)?;
        }
        let server_version = self.next_id();
        let uri = if let Some(previous) = self.open.get(&b.path) {
            if previous.version == b.doc.version {
                return Ok(());
            }
            let mut change = json!({"text":b.text.text});
            if self.incremental {
                change["range"] = json!({"start":{"line":0,"character":0},"end":previous.end});
            }
            self.client.send(notice(
                "textDocument/didChange",
                json!({
                    "textDocument":{"uri":previous.uri,"version":server_version},
                    "contentChanges":[change]
                }),
            ))?;
            previous.uri.clone()
        } else {
            let uri = self.launch().uri(&b.path)?;
            let provider = Provider::for_path(&b.path).unwrap();
            self.client.send(notice(
                "textDocument/didOpen",
                json!({
                    "textDocument":{"uri":uri,"languageId":provider.language,
                        "text":b.text.text,"version":server_version}
                }),
            ))?;
            uri
        };
        let end = Lines::new(&b.text.text).position(b.text.text.len());
        self.open.insert(
            b.path.clone(),
            Open {
                uri,
                document: b.doc.id,
                version: b.doc.version,
                server_version,
                end,
            },
        );
        Ok(())
    }

    pub fn saved(&mut self, b: &Buffer) -> Result<()> {
        if !self.initialized || !self.supports(b) {
            return Ok(());
        }
        self.sync(b)?;
        let mut params = json!({"textDocument":{"uri":self.open[&b.path].uri}});
        if self.include_saved_text {
            params["text"] = json!(b.original)
        }
        self.client.send(notice("textDocument/didSave", params))
    }

    pub(super) fn ask(&mut self, b: &Buffer, kind: Method, tx: &mut Tx) -> Result<()> {
        self.sync(b)?;
        let lines = Lines::new(&b.text.text);
        let mut args = json!({"textDocument":{"uri":self.open[&b.path].uri}});
        let position = lines.position(b.modal_cursor());
        args["position"] = position;
        let method = match &kind {
            Method::Complete => "textDocument/completion",
            Method::References => {
                args["context"] = json!({"includeDeclaration":true});
                "textDocument/references"
            }
            Method::Rename(name) => {
                args["newName"] = json!(name);
                "textDocument/rename"
            }
            Method::Actions => {
                args.as_object_mut().unwrap().remove("position");
                let (start, end) = b.text.range();
                args["range"] = json!({"start":lines.position(start),"end":lines.position(end)});
                let issues = b
                    .issues()
                    .filter(|issue| issue.span.start <= end && start <= issue.span.end)
                    .filter_map(|issue| issue.raw.as_ref())
                    .take(32)
                    .collect::<Vec<_>>();
                args["context"] = json!({"diagnostics":issues,"triggerKind":1});
                "textDocument/codeAction"
            }
        };
        if let Some(previous) = self.pending.take() {
            self.client.cancel(previous.id)
        }
        let id = self.next_id();
        self.client.send(client::request(id, method, args))?;
        let expires = tx.clock() + 12.;
        self.pending = Some(Pending {
            id,
            kind,
            model: b.text.model_id(),
            selection: (b.text.anchor, b.text.focus),
            version: b.doc.version,
            expires,
        });
        tx.wake_at(expires);
        Ok(())
    }

    fn fresh(&self, b: &Buffer, request: &Pending) -> bool {
        request.model == b.text.model_id()
            && request.version == b.doc.version
            && request.selection == (b.text.anchor, b.text.focus)
            && b.text.preedit().is_none()
    }

    fn diagnostics(&self, pane: &mut Pane, params: &Value) {
        let Some(uri) = params["uri"].as_str() else {
            return;
        };
        let Some(b) = pane.tabs.iter_mut().find(|b| {
            self.open.get(&b.path).is_some_and(|entry| {
                entry.uri == uri
                    && entry.document == b.doc.id
                    && entry.version == b.doc.version
                    && params["version"]
                        .as_u64()
                        .is_none_or(|v| v == entry.server_version)
            })
        }) else {
            return;
        };
        let lines = Lines::new(&b.text.text);
        let mut diagnostics = vec![];
        for raw in params["diagnostics"]
            .as_array()
            .into_iter()
            .flatten()
            .take(128)
        {
            let Ok(span) = lines.span(&raw["range"]) else {
                continue;
            };
            let Some(message) = raw["message"].as_str() else {
                continue;
            };
            diagnostics.push(syntax::Issue {
                span,
                message: message
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(350)
                    .collect(),
                error: raw["severity"].as_u64().unwrap_or(1) == 1,
                raw: Some(raw.clone()),
            });
        }
        b.diagnostics = Some((b.doc.version, diagnostics));
    }

    fn update(&mut self, pane: &mut Pane, now: f64, tx: &mut Tx) -> Result<bool> {
        let mut dirty = false;
        if self
            .pending
            .as_ref()
            .is_some_and(|p| now >= p.expires || pane.current().is_none_or(|b| !self.fresh(b, p)))
        {
            let p = self.pending.take().unwrap();
            self.client.cancel(p.id);
            if now >= p.expires {
                pane.error = Some("Language request timed out".into());
            }
            dirty = true;
        }
        let closed = self
            .open
            .iter()
            .filter(|(_, entry)| !pane.tabs.iter().any(|b| b.doc.id == entry.document))
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        for path in closed {
            self.close(&path)?;
        }
        let Some(b) = pane
            .current()
            .filter(|b| self.initialized && self.supports(b))
        else {
            return Ok(dirty);
        };
        let key = Some((b.doc.id, b.doc.version));
        if self.watched != key {
            let delay = if self.open.contains_key(&b.path) {
                0.15
            } else {
                0.
            };
            self.watched = key;
            self.due = Some(now + delay);
            tx.wake_at(now + delay);
        }
        if self.due.is_some_and(|due| now >= due) && b.text.preedit().is_none() {
            self.due = None;
            self.sync(b)?;
        }
        Ok(dirty)
    }
}

pub(in crate::editor) fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(mut server) = s.editor.pane.language.server.take() else {
        return false;
    };
    let mut dirty = false;
    let mut completed = None;
    while let Some(update) = server.client.poll() {
        dirty = true;
        let pane = &mut s.editor.pane;
        match update {
            Update::Initialized(capabilities) => {
                let sync = &capabilities["textDocumentSync"];
                server.incremental = sync == 2 || sync["change"] == 2;
                server.include_saved_text = sync["save"]["includeText"] == true;
                server.initialized = true;
            }
            Update::Reply(id, response) => {
                if !server.pending.as_ref().is_some_and(|p| p.id == id) {
                    continue;
                }
                let pending = server.pending.take().unwrap();
                if pane.current().is_some_and(|b| server.fresh(b, &pending))
                    && pane.language.dialog.is_none()
                    && pane.picker.is_none()
                    && pane.discard.is_none()
                {
                    completed = Some((pending.kind, response));
                }
            }
            Update::Diagnostics(params) => server.diagnostics(pane, &params),
            Update::Stopped(error) => {
                for b in &mut pane.tabs {
                    b.diagnostics = None;
                }
                pane.error = Some(error);
                return true;
            }
        }
    }
    match server.update(&mut s.editor.pane, now, tx) {
        Ok(changed) => dirty |= changed,
        Err(e) => {
            s.editor.pane.error = Some(format!("{e:#}"));
            dirty = true;
        }
    }
    s.editor.pane.language.server = Some(server);
    if let Some((kind, reply)) = completed
        && let Err(error) = reply
            .map_err(anyhow::Error::msg)
            .and_then(|value| super::reply(s, kind, value, tx))
    {
        s.editor.pane.error = Some(format!("{error:#}"));
    }
    dirty
}
