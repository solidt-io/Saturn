//! A read replica of completed chat snapshots. The environment owns the live session.
//! Callers must authorize access and derive the scope from authenticated identities.

use std::path::Path;

use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use saturn_base::protocol::{ChatItem, ChatState};

pub mod api;
pub mod docs;
pub mod issues;

pub struct Archive(Connection);

/// Stable IDs, independent of user-editable machine names.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub organization: &'a str,
    pub owner: &'a str,
    pub environment: &'a str,
}

pub fn personal(environment: &str) -> Scope<'_> {
    Scope {
        organization: "personal",
        owner: "local",
        environment,
    }
}

pub struct Transcript {
    pub revision: i64,
    pub items: Vec<ChatItem>,
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA secure_delete=ON;
             CREATE TABLE IF NOT EXISTS history_settings (enabled INTEGER NOT NULL);
             INSERT INTO history_settings SELECT 0 WHERE NOT EXISTS (SELECT 1 FROM history_settings);
             CREATE TABLE IF NOT EXISTS history_options (name TEXT PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS history_exclusions (
                environment TEXT NOT NULL, session TEXT NOT NULL,
                PRIMARY KEY(environment, session)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS transcripts (
                organization TEXT NOT NULL,
                owner TEXT NOT NULL,
                environment TEXT NOT NULL,
                session TEXT NOT NULL,
                revision INTEGER NOT NULL CHECK (revision > 0),
                items TEXT NOT NULL,
                PRIMARY KEY (organization, owner, environment, session)
             ) WITHOUT ROWID;",
        )?;
        Ok(Self(db))
    }

    pub fn enabled(&self) -> Result<bool> {
        Ok(self
            .0
            .query_row("SELECT enabled FROM history_settings", [], |row| row.get(0))?)
    }

    pub fn enable(&mut self, enabled: bool) -> Result<()> {
        let tx = self.0.transaction()?;
        tx.execute("UPDATE history_settings SET enabled=?1", [enabled])?;
        if !enabled {
            tx.execute("DELETE FROM transcripts", [])?;
            tx.execute("DELETE FROM history_options", [])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn include_saved(&self) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM history_options WHERE name='saved')",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn set_include_saved(&self, enabled: bool) -> Result<()> {
        if enabled {
            ensure!(self.enabled()?, "Enable private history first");
            self.0
                .execute("INSERT OR IGNORE INTO history_options VALUES ('saved')", [])?;
        } else {
            self.0
                .execute("DELETE FROM history_options WHERE name='saved'", [])?;
        }
        Ok(())
    }

    pub fn excluded(&self, environment: &str, session: &str) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM history_exclusions WHERE environment=?1 AND session=?2)",
            params![environment, session],
            |r| r.get(0),
        )?)
    }

    pub fn exclusions(&self, environment: &str) -> Result<Vec<String>> {
        let mut stmt = self.0.prepare(
            "SELECT session FROM history_exclusions WHERE environment=?1 ORDER BY session",
        )?;
        Ok(stmt
            .query_map([environment], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_excluded(&mut self, environment: &str, session: &str, excluded: bool) -> Result<()> {
        ensure!(
            !session.is_empty() && session.len() <= 256,
            "Invalid session"
        );
        let tx = self.0.transaction()?;
        if excluded {
            tx.execute(
                "INSERT OR IGNORE INTO history_exclusions VALUES (?1,?2)",
                params![environment, session],
            )?;
            tx.execute("DELETE FROM transcripts WHERE organization='personal' AND owner='local' AND environment=?1 AND session=?2", params![environment,session])?;
        } else {
            tx.execute(
                "DELETE FROM history_exclusions WHERE environment=?1 AND session=?2",
                params![environment, session],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn forget(&self, environment: &str, session: Option<&str>) -> Result<()> {
        self.0.execute(
            "DELETE FROM transcripts WHERE environment=?1 AND (?2 IS NULL OR session=?2)",
            params![environment, session],
        )?;
        Ok(())
    }

    /// The single-owner relay serializes snapshots by receipt time. Never store
    /// terminal data, tool output, reasoning, image references or live controls.
    pub fn remember(&self, environment: &str, at: i64, chat: &ChatState) -> Result<()> {
        if !self.enabled()?
            || !chat.ready
            || chat.busy
            || self.excluded(environment, &chat.session_id)?
        {
            return Ok(());
        }
        let items: Vec<_> = chat
            .items
            .iter()
            .filter_map(|item| match item {
                ChatItem::User { id, text, .. } => Some(ChatItem::User {
                    id: id.clone(),
                    text: text.clone(),
                    images: None,
                }),
                ChatItem::Assistant { .. } => Some(item.clone()),
                _ => None,
            })
            .collect();
        if items.is_empty() {
            return Ok(());
        }
        self.mirror(
            personal(environment),
            at,
            &ChatState {
                suggestions: false,
                suggestion: None,
                session_id: chat.session_id.clone(),
                items,
                ready: true,
                busy: false,
                approvals: vec![],
                background: 0,
            },
        )?;
        Ok(())
    }

    pub fn recent(&self, environment: &str) -> Result<Vec<(String, i64, String)>> {
        let mut stmt=self.0.prepare("SELECT session,revision,substr(json_extract(items,'$[0].text'),1,100) FROM transcripts WHERE organization='personal' AND owner='local' AND environment=?1 ORDER BY revision DESC")?;
        Ok(stmt
            .query_map([environment], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The source must persist a strictly increasing revision per session across restarts.
    /// Returns true only for a new snapshot. Never persist pending approval controls.
    pub fn mirror(&self, scope: Scope<'_>, revision: i64, chat: &ChatState) -> Result<bool> {
        ensure!(revision > 0, "invalid source revision");
        ensure!(
            !scope.organization.is_empty()
                && !scope.owner.is_empty()
                && !scope.environment.is_empty()
                && !chat.session_id.is_empty(),
            "missing transcript identity"
        );
        if !chat.ready {
            return Ok(false);
        }
        let changed = self.0.execute(
            "INSERT INTO transcripts (organization, owner, environment, session, revision, items)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (organization, owner, environment, session) DO UPDATE SET
                revision = excluded.revision, items = excluded.items
             WHERE excluded.revision > transcripts.revision",
            params![
                scope.organization,
                scope.owner,
                scope.environment,
                chat.session_id,
                revision,
                serde_json::to_string(&chat.items)?
            ],
        )?;
        Ok(changed == 1)
    }

    pub fn read(&self, scope: Scope<'_>, session: &str) -> Result<Option<Transcript>> {
        let row = self
            .0
            .query_row(
                "SELECT revision, items FROM transcripts
             WHERE organization = ?1 AND owner = ?2 AND environment = ?3 AND session = ?4",
                params![scope.organization, scope.owner, scope.environment, session],
                |row| Ok((row.get(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        row.map(|(revision, json)| {
            Ok(Transcript {
                revision,
                items: serde_json::from_str(&json)?,
            })
        })
        .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: Scope = Scope {
        organization: "org",
        owner: "alice",
        environment: "desktop",
    };

    fn chat(text: &str) -> ChatState {
        ChatState {
            suggestions: false,
            suggestion: None,
            session_id: "s1".into(),
            items: vec![ChatItem::Assistant {
                id: "a".into(),
                text: text.into(),
            }],
            busy: false,
            approvals: vec![],
            background: 0,
            ready: true,
        }
    }

    #[test]
    fn replay_and_partial_history_cannot_replace_newer_text() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("hub.db");
        let archive = Archive::open(&path)?;
        assert!(archive.mirror(HOME, 1, &chat("part"))?);
        assert!(archive.mirror(HOME, 3, &chat("complete"))?);
        drop(archive);
        let archive = Archive::open(&path)?;
        assert!(!archive.mirror(HOME, 3, &chat("complete"))?);
        assert!(!archive.mirror(HOME, 2, &chat("partial"))?);
        assert!(!archive.mirror(
            HOME,
            4,
            &ChatState {
                ready: false,
                items: vec![],
                ..chat("")
            }
        )?);
        let saved = archive.read(HOME, "s1")?.unwrap();
        assert_eq!(saved.revision, 3);
        assert_eq!(saved.items, chat("complete").items);
        Ok(())
    }

    #[test]
    fn excluding_a_copy_blocks_late_writes_and_survives_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("hub.db");
        let mut archive = Archive::open(&path)?;
        archive.enable(true)?;
        archive.remember("desk", 1, &chat("private"))?;
        assert_eq!(archive.recent("desk")?.len(), 1);
        archive.set_excluded("desk", "s1", true)?;
        assert!(archive.recent("desk")?.is_empty());
        archive.remember("desk", 2, &chat("late"))?;
        assert!(archive.recent("desk")?.is_empty());
        archive.enable(false)?;
        drop(archive);
        let mut archive = Archive::open(&path)?;
        archive.enable(true)?;
        archive.remember("desk", 3, &chat("still private"))?;
        archive.remember("other", 3, &chat("other"))?;
        assert_eq!(archive.exclusions("desk")?, vec!["s1"]);
        assert!(archive.recent("desk")?.is_empty());
        assert_eq!(archive.recent("other")?.len(), 1);
        archive.set_excluded("desk", "s1", false)?;
        archive.remember("desk", 4, &chat("visible"))?;
        assert_eq!(archive.recent("desk")?.len(), 1);
        Ok(())
    }

    #[test]
    fn same_session_id_has_independent_histories() -> Result<()> {
        let archive = Archive::open(Path::new(":memory:"))?;
        archive.mirror(HOME, 1, &chat("private"))?;
        for other in [
            Scope {
                organization: "other",
                ..HOME
            },
            Scope {
                owner: "bob",
                ..HOME
            },
            Scope {
                environment: "laptop",
                ..HOME
            },
        ] {
            assert!(archive.read(other, "s1")?.is_none());
            assert!(archive.mirror(other, 1, &chat("other"))?);
        }
        assert!(archive.read(HOME, "s2")?.is_none());
        assert_eq!(
            archive.read(HOME, "s1")?.unwrap().items,
            chat("private").items
        );
        Ok(())
    }
}
