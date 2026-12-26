//! A library is selected by the caller's authority, never by a member request.
use crate::issues::Hub;
use anyhow::{Result, ensure};
use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

pub(crate) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS pages (
            id INTEGER PRIMARY KEY AUTOINCREMENT, scope TEXT NOT NULL,
            parent INTEGER REFERENCES pages(id), version INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS pages_scope ON pages(scope,parent);
        CREATE TABLE IF NOT EXISTS page_versions (
            page INTEGER NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
            version INTEGER NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL,
            task TEXT, author TEXT, updated INTEGER NOT NULL, PRIMARY KEY(page,version));",
    )?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub id: i64,
    pub version: i64,
    pub parent: Option<i64>,
    pub task: Option<String>,
    pub title: String,
    pub body: String,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum Request {
    List { query: Option<String> },
    Read { id: i64, version: Option<i64> },
    Save { page: Page },
    Remove { id: i64, version: i64 },
}

#[derive(Serialize, Deserialize)]
pub struct Revision {
    pub version: i64,
    pub updated: i64,
    pub author: Option<String>,
    pub title: String,
}

#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub id: i64,
    pub parent: Option<i64>,
    pub task: Option<String>,
    #[serde(flatten)]
    pub revision: Revision,
}

#[derive(Serialize, Deserialize)]
pub struct Library {
    pub pages: Vec<Entry>,
    pub page: Option<Page>,
    pub history: Vec<Revision>,
}

impl Hub {
    pub fn documents(
        &mut self,
        project: Option<&str>,
        req: Request,
        actor: Option<&str>,
    ) -> Result<Library> {
        let scope = match project {
            Some(id) => {
                ensure!(
                    actor.is_none() && !id.is_empty() && id.len() <= 1024,
                    "Invalid project"
                );
                format!("private/{id}")
            }
            None => {
                ensure!(self.settings()?.enabled, "Hub disabled");
                "team".into()
            }
        };
        let write = matches!(req, Request::Save { .. } | Request::Remove { .. });
        let tx = self.0.transaction_with_behavior(if write {
            TransactionBehavior::Immediate
        } else {
            TransactionBehavior::Deferred
        })?;
        let mut search = String::new();
        let selection = match req {
            Request::List { query } => {
                search = query.unwrap_or_default().to_lowercase();
                ensure!(search.len() <= 512, "Search too long");
                None
            }
            Request::Read { id, version } => Some((id, version)),
            Request::Remove { id, version } => {
                ensure!(
                    !tx.prepare("SELECT 1 FROM pages WHERE scope=? AND parent=?")?
                        .exists(params![scope, id])?,
                    "Move child pages first"
                );
                ensure!(
                    tx.execute(
                        "DELETE FROM pages WHERE scope=? AND id=? AND version=?",
                        params![scope, id, version]
                    )? == 1,
                    "Page changed or no longer exists"
                );
                None
            }
            Request::Save { mut page } => {
                page.title = page.title.trim().to_owned();
                ensure!(
                    !page.title.is_empty()
                        && page.title.len() <= 512
                        && page.body.len() <= 256 * 1024,
                    "Invalid title or page exceeds 256 KiB"
                );
                if let Some(task) = &page.task {
                    ensure!(!task.is_empty() && task.len() <= 1024, "Invalid task");
                    if project.is_none() {
                        ensure!(
                            tx.prepare("SELECT 1 FROM issues WHERE CAST(id AS TEXT)=?")?
                                .exists([task])?,
                            "Unknown issue"
                        );
                    }
                }
                let mut ancestor = page.parent;
                while let Some(id) = ancestor {
                    ensure!(id != page.id, "Cannot nest a page inside itself");
                    ancestor = tx.query_row(
                        "SELECT parent FROM pages WHERE scope=? AND id=?",
                        params![scope, id],
                        |r| r.get(0),
                    )?;
                }
                if page.id == 0 && page.version == 0 {
                    tx.execute(
                        "INSERT INTO pages(scope,parent,version) VALUES(?,?,1)",
                        params![scope, page.parent],
                    )?;
                    page.id = tx.last_insert_rowid();
                } else {
                    let updated = tx.execute(
                        "UPDATE pages SET parent=?,version=version+1 WHERE scope=? AND id=? AND version=?",
                        params![page.parent, scope, page.id, page.version],
                    )?;
                    ensure!(updated == 1, "Page changed or no longer exists");
                }
                tx.execute(
                    "INSERT INTO page_versions VALUES(?,?,?,?,?,?,unixepoch()*1000)",
                    params![
                        page.id,
                        page.version + 1,
                        page.title,
                        page.body,
                        page.task,
                        actor
                    ],
                )?;
                Some((page.id, None))
            }
        };
        let mut list = tx.prepare("SELECT p.id,p.parent,v.task,v.version,v.updated,v.author,v.title,v.body
            FROM pages p JOIN page_versions v ON p.id=v.page AND p.version=v.version WHERE p.scope=? ORDER BY v.title COLLATE NOCASE,p.id")?;
        let pages = list
            .query_map([&scope], |r| {
                let title: String = r.get(6)?;
                if !search.is_empty()
                    && !title.to_lowercase().contains(&search)
                    && !r.get::<_, String>(7)?.to_lowercase().contains(&search)
                {
                    return Ok(None);
                }
                Ok(Some(Entry {
                    id: r.get(0)?,
                    parent: r.get(1)?,
                    task: r.get(2)?,
                    revision: Revision {
                        version: r.get(3)?,
                        updated: r.get(4)?,
                        author: r.get(5)?,
                        title,
                    },
                }))
            })?
            .filter_map(|row| row.transpose())
            .collect::<rusqlite::Result<_>>()?;
        drop(list);
        let mut history = vec![];
        let mut page = None;
        if let Some((id, version)) = selection {
            page = Some(tx.query_row(
                "SELECT p.parent,v.task,v.version,v.title,v.body FROM pages p JOIN page_versions v ON p.id=v.page
                 WHERE p.scope=? AND p.id=? AND v.version=coalesce(?,p.version)",
                params![scope, id, version],
                |r| Ok(Page {
                    id, parent:r.get(0)?, task:r.get(1)?, version:r.get(2)?, title:r.get(3)?, body:r.get(4)?,
                }),
            )?);
            let mut versions = tx.prepare(
                "SELECT version,updated,author,title FROM page_versions WHERE page=? ORDER BY version DESC",
            )?;
            history = versions
                .query_map([id], |r| {
                    Ok(Revision {
                        version: r.get(0)?,
                        updated: r.get(1)?,
                        author: r.get(2)?,
                        title: r.get(3)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
        }
        tx.commit()?;
        Ok(Library {
            pages,
            page,
            history,
        })
    }
}
