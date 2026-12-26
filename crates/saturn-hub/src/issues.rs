//! One organization per server. Member credentials grant access to shared issues and pages.
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

pub struct Hub(pub(crate) Connection, String);

#[derive(Serialize, Deserialize)]
pub struct Settings {
    pub joined: Option<String>,
    pub enabled: bool,
    pub organization: String,
    pub members: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Backlog,
    Ready,
    Doing,
    Review,
    Done,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    #[default]
    None,
    Urgent,
    High,
    Normal,
    Low,
}

#[derive(Serialize, Deserialize)]
pub struct Comment {
    pub id: i64,
    pub issue: i64,
    pub author: Option<String>,
    pub created: i64,
    pub body: String,
}

#[derive(Serialize, Deserialize)]
pub struct Issue {
    pub id: i64,
    pub version: i64,
    pub title: String,
    pub body: String,
    pub labels: Vec<String>,
    pub stage: Stage,
    pub assignee: String,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub parent: Option<i64>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum Request {
    List,
    Poll { revision: String },
    Save { issue: Issue },
    Thread { issue: i64 },
    Comment { issue: i64, body: String },
}

#[derive(Serialize, Deserialize)]
pub struct Activity {
    pub version: i64,
    pub author: Option<String>,
    pub created: i64,
    pub summary: String,
}

#[derive(Serialize, Deserialize)]
pub struct Board {
    #[serde(default)]
    pub activity: Vec<Activity>,
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub unchanged: bool,
    pub organization: String,
    pub members: Vec<String>,
    pub issues: Vec<Issue>,
    #[serde(default)]
    pub comments: Vec<Comment>,
}

impl Hub {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS settings (singleton INTEGER PRIMARY KEY CHECK(singleton=1), enabled INTEGER NOT NULL, organization TEXT NOT NULL);
        INSERT OR IGNORE INTO settings VALUES(1,0,'Personal');
        CREATE TABLE IF NOT EXISTS joined(singleton INTEGER PRIMARY KEY CHECK(singleton=1), url TEXT NOT NULL, token TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS members(name TEXT PRIMARY KEY COLLATE NOCASE, digest BLOB NOT NULL UNIQUE);
        CREATE TABLE IF NOT EXISTS issues(id INTEGER PRIMARY KEY, version INTEGER NOT NULL, data TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS issue_activity(issue INTEGER NOT NULL REFERENCES issues(id), version INTEGER NOT NULL, author TEXT, created INTEGER NOT NULL, summary TEXT NOT NULL, PRIMARY KEY(issue,version));
        CREATE TABLE IF NOT EXISTS comments(id INTEGER PRIMARY KEY, issue INTEGER NOT NULL REFERENCES issues(id), author TEXT, created INTEGER NOT NULL, body TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS comments_by_issue ON comments(issue,id);")?;
        db.pragma_update(None, "foreign_keys", true)?;
        crate::docs::init(&db)?;
        Ok(Self(db, uuid::Uuid::new_v4().simple().to_string()))
    }

    pub fn joined(&self) -> Result<Option<(String, String)>> {
        Ok(self
            .0
            .query_row("SELECT url,token FROM joined", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?)
    }

    pub fn join(&self, url: &str, token: &str) -> Result<Settings> {
        ensure!(
            !self.settings()?.enabled,
            "Disable hosting before joining another Hub"
        );
        self.0.execute(
            "INSERT OR REPLACE INTO joined VALUES(1,?1,?2)",
            params![url, token],
        )?;
        self.settings()
    }

    pub fn leave(&self) -> Result<Settings> {
        self.0.execute("DELETE FROM joined", [])?;
        self.settings()
    }

    pub fn settings(&self) -> Result<Settings> {
        let (enabled, organization) =
            self.0
                .query_row("SELECT enabled, organization FROM settings", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
        let members = self
            .0
            .prepare("SELECT name FROM members ORDER BY name")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Settings {
            joined: self.joined()?.map(|j| j.0),
            enabled,
            organization,
            members,
        })
    }

    pub fn configure(&self, enabled: bool, name: &str) -> Result<Settings> {
        let name = name.trim();
        ensure!(
            self.joined()?.is_none(),
            "Disconnect from the joined Hub first"
        );
        ensure!(
            !name.is_empty() && name.len() <= 128,
            "Enter an organization name"
        );
        self.0.execute(
            "UPDATE settings SET enabled=?1,organization=?2",
            params![enabled, name],
        )?;
        self.settings()
    }

    pub fn invite(&self, name: &str) -> Result<String> {
        ensure!(self.settings()?.enabled, "Hub disabled");
        let name = name.trim();
        ensure!(!name.is_empty() && name.len() <= 80, "Enter a member name");
        let token = format!(
            "sat_{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        self.0.execute(
            "INSERT INTO members VALUES(?1,?2)",
            params![name, Sha256::digest(token.as_bytes()).as_slice()],
        )?;
        Ok(token)
    }

    pub fn revoke(&self, name: &str) -> Result<Settings> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute("INSERT INTO issue_activity(issue,version,created,summary)
            SELECT id,version+1,unixepoch()*1000,'Removed assignee when membership ended' FROM issues
            WHERE json_extract(data,'$.assignee')=?1 COLLATE NOCASE", [name])?;
        tx.execute(
            "UPDATE issues SET data=json_set(data,'$.assignee',''), version=version+1
             WHERE json_extract(data,'$.assignee')=?1 COLLATE NOCASE",
            [name],
        )?;
        tx.execute("DELETE FROM members WHERE name=?1", [name])?;
        tx.commit()?;
        self.settings()
    }

    pub fn member(&self, token: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT name FROM members,settings WHERE enabled=1 AND digest=?1",
                [Sha256::digest(token.as_bytes()).as_slice()],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn board(&mut self, req: Request, actor: Option<&str>) -> Result<Board> {
        let Settings {
            joined: _,
            enabled,
            organization,
            members,
        } = self.settings()?;
        ensure!(enabled, "Hub disabled");
        // All board writes use this connection. The instance id invalidates
        // cached revisions after reopening the database or switching Hubs.
        let revision = || {
            format!(
                "{}-{}-{}",
                self.1,
                self.0.total_changes(),
                self.0
                    .query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
                    .unwrap_or_default()
            )
        };
        if let Request::Poll { revision: previous } = &req
            && *previous == revision()
        {
            return Ok(Board {
                revision: previous.to_owned(),
                unchanged: true,
                organization,
                members,
                issues: vec![],
                comments: vec![],
                activity: vec![],
            });
        }
        let mut activity = Vec::new();
        let mut comments = Vec::new();
        if let Request::Thread { issue } | Request::Comment { issue, .. } = &req {
            ensure!(
                self.0.query_row(
                    "SELECT EXISTS(SELECT 1 FROM issues WHERE id=?1)",
                    [issue],
                    |r| r.get::<_, bool>(0)
                )?,
                "Unknown issue"
            );
            if let Request::Comment { body, .. } = &req {
                let body = body.trim();
                ensure!(!body.is_empty() && body.len() <= 8192, "Invalid comment");
                self.0.execute("INSERT INTO comments(issue,author,created,body) VALUES(?1,?2,unixepoch()*1000,?3)", params![issue,actor,body])?;
            }
            let mut history = self.0.prepare("SELECT version,author,created,summary FROM issue_activity WHERE issue=?1 ORDER BY version DESC LIMIT 100")?;
            activity = history
                .query_map([issue], |r| {
                    Ok(Activity {
                        version: r.get(0)?,
                        author: r.get(1)?,
                        created: r.get(2)?,
                        summary: r.get(3)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            let mut query = self.0.prepare(
                "SELECT id,author,created,body FROM comments WHERE issue=?1 ORDER BY id",
            )?;
            comments = query
                .query_map([issue], |r| {
                    Ok(Comment {
                        id: r.get(0)?,
                        issue: *issue,
                        author: r.get(1)?,
                        created: r.get(2)?,
                        body: r.get(3)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
        }
        if let Request::Save { mut issue } = req {
            issue.title = issue.title.trim().to_owned();
            ensure!(
                !issue.title.is_empty() && issue.title.len() <= 256 && issue.body.len() <= 65536,
                "Invalid issue title or description"
            );
            ensure!(
                issue.labels.len() <= 32
                    && issue
                        .labels
                        .iter()
                        .all(|l| !l.trim().is_empty() && l.len() <= 64),
                "Invalid labels"
            );
            ensure!(
                issue.assignee.is_empty() || members.contains(&issue.assignee),
                "Unknown assignee"
            );
            if let Some(parent) = issue.parent {
                // Check the whole ancestor chain so moving a subtree cannot create a cycle.
                let mut ancestor = Some(parent);
                let mut seen = std::collections::BTreeSet::new();
                while let Some(id) = ancestor {
                    ensure!(id != issue.id && seen.insert(id), "Circular parent issue");
                    ancestor = self.0.query_row(
                        "SELECT json_extract(data,'$.parent') FROM issues WHERE id=?1",
                        [id],
                        |r| r.get(0),
                    )?;
                }
            }
            let tx = self.0.unchecked_transaction()?;
            let data = serde_json::to_string(&issue)?;
            let summary;
            if issue.id == 0 && issue.version == 0 {
                tx.execute("INSERT INTO issues(version,data) VALUES(1,?1)", [data])?;
                issue.id = tx.last_insert_rowid();
                summary = "Created issue".to_string();
            } else {
                let previous: Option<String> = tx
                    .query_row(
                        "SELECT data FROM issues WHERE id=?1 AND version=?2",
                        params![issue.id, issue.version],
                        |r| r.get(0),
                    )
                    .optional()?;
                let previous: Issue = serde_json::from_str(&previous.ok_or_else(|| {
                    anyhow::anyhow!("Issue changed. Refresh before editing again.")
                })?)?;
                let old = serde_json::to_value(previous)?;
                let new = serde_json::to_value(&issue)?;
                let mut changes = Vec::new();
                for (field, label) in [
                    ("title", "title"),
                    ("body", "description"),
                    ("assignee", "assignee"),
                    ("labels", "labels"),
                    ("priority", "priority"),
                    ("parent", "parent"),
                ] {
                    if old[field] != new[field] {
                        changes.push(label.to_string());
                    }
                }
                if old["stage"] != new["stage"] {
                    let stage = |value: &serde_json::Value| match value.as_str() {
                        Some("doing") => "In progress",
                        Some("ready") => "Ready",
                        Some("done") => "Done",
                        Some("review") => "Review",
                        _ => "Backlog",
                    };
                    changes.push(format!(
                        "status ({} → {})",
                        stage(&old["stage"]),
                        stage(&new["stage"])
                    ));
                }
                summary = if changes.is_empty() {
                    "Saved issue".to_string()
                } else {
                    format!("Changed {}", changes.join(", "))
                };
                ensure!(
                    tx.execute(
                        "UPDATE issues SET version=version+1,data=?1 WHERE id=?2 AND version=?3",
                        params![data, issue.id, issue.version]
                    )? == 1,
                    "Issue changed. Refresh before editing again."
                );
            }
            tx.execute("INSERT INTO issue_activity(issue,version,author,created,summary) VALUES(?1,?2,?3,unixepoch()*1000,?4)",params![issue.id,issue.version+1,actor,summary])?;
            tx.commit()?;
        }
        let mut issues = Vec::new();
        let mut stmt = self
            .0
            .prepare("SELECT id,version,data FROM issues ORDER BY id DESC")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let mut issue: Issue = serde_json::from_str(&row.get::<_, String>(2)?)?;
            issue.id = row.get(0)?;
            issue.version = row.get(1)?;
            issues.push(issue);
        }
        Ok(Board {
            revision: revision(),
            unchanged: false,
            organization,
            members,
            issues,
            comments,
            activity,
        })
    }
}
