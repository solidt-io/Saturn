use super::*;

/// In-memory history keeps the sample off the filesystem and network.
#[derive(Default)]
pub(in crate::pages) struct Memory {
    scopes: HashMap<String, Store>,
}
#[derive(Default)]
struct Store {
    next: u64,
    pages: BTreeMap<u64, Vec<Page>>,
}

fn revision(page: &Page) -> Revision {
    Revision {
        version: page.version,
        author: Some("Ada".into()),
        updated: 1_766_000_000_000 + page.version as i64 * 1000,
        title: page.title.clone(),
    }
}
impl Store {
    fn new(scope: &str) -> Self {
        let mut store = Self::default();
        let seed = match scope {
            "project:saturn" => Some((
                "Workspace notes",
                "Keep the active thread and draft during a layout reload.",
                "saturn/1",
            )),
            "shared" => Some((
                "Onboarding guide",
                "## Welcome\n\n- [x] Open a shared task\n- [ ] Publish the guide",
                "1",
            )),
            _ => None,
        };
        if let Some((title, body, task)) = seed {
            store.next = 1;
            store.pages.insert(
                1,
                vec![Page {
                    id: 1,
                    version: 1,
                    parent: None,
                    task: Some(task.into()),
                    title: title.into(),
                    body: body.into(),
                }],
            );
        }
        store
    }

    fn latest(&self, id: u64) -> Result<&Page> {
        self.pages
            .get(&id)
            .and_then(|v| v.last())
            .ok_or_else(|| anyhow::anyhow!("Page changed or no longer exists"))
    }

    fn call(&mut self, req: Request) -> Result<Response> {
        let mut reply = Response::default();
        let mut search = String::new();
        let selection = match req {
            Request::List { query } => {
                search = query.unwrap_or_default().to_lowercase();
                None
            }
            Request::Read { id, version } => Some((id, version)),
            Request::Remove { id, version } => {
                ensure!(self.latest(id)?.version == version, "Page changed");
                ensure!(
                    !self
                        .pages
                        .values()
                        .any(|v| v.last().is_some_and(|p| p.parent == Some(id))),
                    "Move child pages first"
                );
                self.pages.remove(&id);
                None
            }
            Request::Save { mut page } => {
                page.validate()?;
                let mut next = page.parent;
                while let Some(id) = next {
                    ensure!(id != page.id, "Cannot nest a page inside itself");
                    next = self.latest(id)?.parent;
                }
                if page.id == 0 {
                    self.next += 1;
                    page.id = self.next;
                } else {
                    ensure!(
                        self.latest(page.id)?.version == page.version,
                        "Page changed"
                    );
                }
                page.version += 1;
                let id = page.id;
                self.pages.entry(id).or_default().push(page);
                Some((id, None))
            }
        };
        for page in self.pages.values().filter_map(|v| v.last()) {
            if search.is_empty()
                || page.title.to_lowercase().contains(&search)
                || page.body.to_lowercase().contains(&search)
            {
                reply.pages.push(Entry {
                    id: page.id,
                    parent: page.parent,
                    task: page.task.clone(),
                    revision: revision(page),
                });
            }
        }
        reply
            .pages
            .sort_by_cached_key(|e| e.revision.title.to_lowercase());
        if let Some((id, version)) = selection {
            let latest = self.latest(id)?;
            let pages = &self.pages[&id];
            let mut selected = pages
                .iter()
                .find(|p| p.version == version.unwrap_or(latest.version))
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("Revision unavailable"))?;
            selected.parent = latest.parent;
            reply.page = Some(selected);
            reply.history = pages.iter().rev().map(revision).collect();
        }
        Ok(reply)
    }
}

impl Memory {
    pub fn respond(&mut self, scope: &str, request: &Value) -> Result<Value> {
        let store = self
            .scopes
            .entry(scope.to_owned())
            .or_insert_with(|| Store::new(scope));
        Ok(serde_json::to_value(
            store.call(serde_json::from_value(request.clone())?)?,
        )?)
    }
}
