//! Host-owned catalog. A visible database is a pointer to a private SQLite
//! image. All pointers in one activation change in one catalog transaction.
use std::{
    fs::File,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{Backup, Deletion, Error, Result, StoreInfo, StoreKey, files, sql};

const INIT: &str = "
    BEGIN IMMEDIATE;
    CREATE TABLE IF NOT EXISTS stores (
        id TEXT PRIMARY KEY, plugin TEXT NOT NULL, identity TEXT NOT NULL,
        machine TEXT NOT NULL, workspace TEXT NOT NULL, name TEXT NOT NULL,
        state TEXT NOT NULL CHECK(state IN ('active','disabled','uninstalled','deleting')),
        image TEXT NOT NULL, version INTEGER NOT NULL, generation TEXT NOT NULL,
        last_used INTEGER NOT NULL, revision INTEGER NOT NULL,
        UNIQUE (plugin,identity,machine,workspace,name)
    ) STRICT;
    CREATE TABLE IF NOT EXISTS backups (
        store TEXT NOT NULL REFERENCES stores(id) ON DELETE CASCADE,
        image TEXT NOT NULL, version INTEGER NOT NULL, created INTEGER NOT NULL,
        PRIMARY KEY(store,image)
    ) STRICT;
    CREATE TABLE IF NOT EXISTS pending (
        store TEXT NOT NULL, image TEXT NOT NULL,
        PRIMARY KEY(store,image)
    ) STRICT;
    PRAGMA user_version=1;
    COMMIT;";

const RECORDS: &str = "SELECT id,plugin,identity,machine,workspace,name,state,image,
                              version,generation,last_used,revision FROM stores";

const MAX_BACKUPS: i64 = 8;

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub(crate) struct Record {
    pub id: String,
    pub key: StoreKey,
    pub state: String,
    pub image: String,
    pub version: u32,
    pub generation: String,
    last_used: i64,
    pub revision: u64,
}

fn record(row: &Row<'_>) -> rusqlite::Result<Record> {
    Ok(Record {
        id: row.get(0)?,
        key: StoreKey {
            plugin: row.get(1)?,
            identity: row.get(2)?,
            machine: row.get(3)?,
            workspace: row.get(4)?,
            name: row.get(5)?,
        },
        state: row.get(6)?,
        image: row.get(7)?,
        version: row.get(8)?,
        generation: row.get(9)?,
        last_used: row.get(10)?,
        revision: row.get(11)?,
    })
}

pub(crate) struct Catalog<'a> {
    root: &'a Path,
    sql: Connection,
    _lease: File,
}

impl<'a> Catalog<'a> {
    pub fn open(root: &'a Path, exclusive: bool, init: bool) -> Result<Self> {
        let lease = files::lock(root, exclusive)?;
        let sql = files::catalog(root, init)?;
        let catalog = Self {
            root,
            sql,
            _lease: lease,
        };
        if init {
            let version: u32 = catalog
                .sql
                .query_row("PRAGMA user_version", [], |row| row.get(0))?;
            match version {
                0 => catalog.sql.execute_batch(INIT)?,
                1 => (),
                _ => return Err(Error::Invalid("unknown storage catalog version")),
            }
            // One offline or temporarily inaccessible directory must not
            // prevent management of unrelated stores. Its durable intent
            // stays in the catalog for retry_pending.
            let _ = catalog.recover();
        }
        Ok(catalog)
    }

    pub fn find(&self, key: &StoreKey) -> Result<Option<Record>> {
        Ok(self.sql.query_row(
            &format!("{RECORDS} WHERE plugin=?1 AND identity=?2 AND machine=?3 AND workspace=?4 AND name=?5"),
            params![key.plugin, key.identity, key.machine, key.workspace, key.name], record,
        ).optional()?)
    }

    pub fn get(&self, id: &str) -> Result<Record> {
        Ok(self
            .sql
            .query_row(&format!("{RECORDS} WHERE id=?1"), [id], record)?)
    }

    pub fn available(&self, id: &str) -> Result<Record> {
        let record = self.get(id)?;
        if record.state == "deleting" {
            return Err(Error::Inactive);
        }
        Ok(record)
    }

    pub fn current(&self, record: &Record, hashes: Option<&[String]>) -> Result<Connection> {
        if record.state == "deleting" {
            return Err(Error::Inactive);
        }
        let db = files::image(self.root, &record.id, &record.image, false)?;
        sql::verify(&db, &record.id, record.version, hashes)?;
        Ok(db)
    }

    pub fn touch(&self, id: &str, changed: bool) -> Result<()> {
        self.sql.execute(
            "UPDATE stores SET last_used=?2,revision=revision+?3 WHERE id=?1",
            (id, now(), changed),
        )?;
        Ok(())
    }

    fn backups(&self, id: &str) -> Result<Vec<Backup>> {
        let mut query = self.sql.prepare(
            "SELECT image,version,created FROM backups WHERE store=?1 ORDER BY created DESC,image",
        )?;
        let rows = query.query_map([id], |row| {
            Ok(Backup {
                id: row.get(0)?,
                version: row.get(1)?,
                created: row.get(2)?,
                bytes: 0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn info(&self, record: Record, strict: bool) -> Result<StoreInfo> {
        let mut backups = self.backups(&record.id)?;
        let mut problem = None;
        // A missing or unreadable image stays visible. Its size must never be
        // guessed for an owner confirmation.
        let mut size = |image: &str| match files::bytes(self.root, &record.id, image) {
            Ok(0) => {
                problem = Some("Missing or empty database image".to_owned());
                Ok(0)
            }
            Err(error) if !strict => {
                problem = Some(error.to_string());
                Ok(0)
            }
            other => other,
        };
        let mut bytes = size(&record.image)?;
        for backup in &mut backups {
            backup.bytes = size(&backup.id)?;
            bytes += backup.bytes;
        }
        Ok(StoreInfo {
            id: record.id,
            plugin: record.key.plugin,
            identity: record.key.identity,
            machine: record.key.machine,
            workspace: record.key.workspace,
            name: record.key.name,
            state: record.state,
            version: record.version,
            last_used: record.last_used,
            revision: record.revision,
            backups,
            bytes,
            problem,
        })
    }

    pub fn list(&self) -> Result<Vec<StoreInfo>> {
        let mut stmt = self.sql.prepare(&format!(
            "{RECORDS} ORDER BY plugin,machine,workspace,name,id"
        ))?;
        stmt.query_map([], record)?
            .map(|row| self.info(row?, false))
            .collect()
    }

    fn retain(&self, tx: &Connection, ids: &[&str], state: &str) -> Result<()> {
        for id in ids {
            let record = self.available(id)?;
            if record.state == state || record.state == "uninstalled" {
                continue;
            }
            tx.execute(
                "UPDATE stores SET state=?2,generation=?3,revision=revision+1 WHERE id=?1",
                (id, state, files::new_id()),
            )?;
        }
        Ok(())
    }

    fn require_space(&self, store: &str) -> Result<()> {
        let count: i64 = self.sql.query_row(
            "SELECT count(*) FROM backups WHERE store=?1",
            [store],
            |row| row.get(0),
        )?;
        if count >= MAX_BACKUPS {
            return Err(Error::Limit(
                "eight retained backups, remove a backup before continuing",
            ));
        }
        Ok(())
    }

    /// Journal each new file before opening it. If the process disappears
    /// mid-copy, only the unpublished image is eligible for cleanup.
    pub fn stage(&self, store: &str, source: Option<&Connection>) -> Result<(String, Connection)> {
        if source.is_some() {
            self.require_space(store)?;
        }
        let image = files::new_id();
        self.sql.execute(
            "INSERT INTO pending (store,image) VALUES (?1,?2)",
            (store, &image),
        )?;
        let mut conn = files::image(self.root, store, &image, true)?;
        if let Some(source) = source {
            files::copy(source, &mut conn)?;
        }
        Ok((image, conn))
    }

    fn publish_image(tx: &Connection, store: &str, image: &str) -> Result<()> {
        if tx.execute(
            "DELETE FROM pending WHERE store=?1 AND image=?2",
            (store, image),
        )? != 1
        {
            return Err(Error::Ownership);
        }
        Ok(())
    }

    fn add_backup(tx: &Connection, id: &str, image: &str, version: u32) -> Result<i64> {
        let created = now();
        tx.execute(
            "INSERT INTO backups(store,image,version,created) VALUES (?1,?2,?3,?4)",
            (id, image, version, created),
        )?;
        Ok(created)
    }

    pub fn publish(
        &self,
        set: &[Prepared<'_>],
        disable: &[&str],
        uninstall: &[&str],
    ) -> Result<()> {
        let tx = self.sql.unchecked_transaction()?;
        self.retain(&tx, disable, "disabled")?;
        self.retain(&tx, uninstall, "uninstalled")?;
        for p in set {
            if let Some(old) = &p.old {
                if old.image == p.image && old.state == "active" {
                    continue;
                }
                if old.image != p.image {
                    Self::add_backup(&tx, &p.id, &old.image, old.version)?;
                    Self::publish_image(&tx, &p.id, &p.image)?;
                }
                tx.execute(
                    "UPDATE stores SET state='active',image=?2,version=?3,generation=?4,
                            last_used=?5,revision=revision+1 WHERE id=?1",
                    (&p.id, &p.image, p.version, &p.generation, now()),
                )?;
            } else {
                Self::publish_image(&tx, &p.id, &p.image)?;
                tx.execute(
                    "INSERT INTO stores(id,plugin,identity,machine,workspace,name,state,
                            image,version,generation,last_used,revision)
                            VALUES (?1,?2,?3,?4,?5,?6,'active',?7,?8,?9,?10,1)",
                    params![
                        p.id,
                        p.key.plugin,
                        p.key.identity,
                        p.key.machine,
                        p.key.workspace,
                        p.key.name,
                        p.image,
                        p.version,
                        p.generation,
                        now()
                    ],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn backup(&self, id: &str) -> Result<Backup> {
        let old = self.available(id)?;
        let source = self.current(&old, None)?;
        let (image, db) = self.stage(id, Some(&source))?;
        sql::verify(&db, id, old.version, None)?;
        drop(db);
        let bytes = files::bytes(self.root, id, &image)?;
        let tx = self.sql.unchecked_transaction()?;
        let created = Self::add_backup(&tx, id, &image, old.version)?;
        Self::publish_image(&tx, id, &image)?;
        self.touch(id, true)?;
        tx.commit()?;
        Ok(Backup {
            id: image,
            version: old.version,
            created,
            bytes,
        })
    }

    /// Restore a copy, leaving both the selected backup and the pre-restore
    /// version available. The restored store requires fresh host activation.
    pub fn restore(&self, id: &str, backup_id: &str) -> Result<()> {
        let old = self.available(id)?;
        let version: u32 = self.sql.query_row(
            "SELECT version FROM backups WHERE store=?1 AND image=?2",
            (id, backup_id),
            |row| row.get(0),
        )?;
        let backup = files::image(self.root, id, backup_id, false)?;
        sql::verify(&backup, id, version, None)?;
        let (image, db) = self.stage(id, Some(&backup))?;
        sql::verify(&db, id, version, None)?;
        drop(db);
        let tx = self.sql.unchecked_transaction()?;
        Self::add_backup(&tx, id, &old.image, old.version)?;
        Self::publish_image(&tx, id, &image)?;
        tx.execute(
            "UPDATE stores SET state='disabled',generation=?2,image=?3,version=?4,
                    revision=revision+1 WHERE id=?1",
            (id, files::new_id(), image, version),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn preview(&self, id: &str, backup_id: Option<&str>) -> Result<Deletion> {
        let store = self.info(self.available(id)?, true)?;
        let bytes = match backup_id {
            None => store.bytes,
            Some(id) => {
                store
                    .backups
                    .iter()
                    .find(|b| b.id == id)
                    .ok_or(Error::NotFound)?
                    .bytes
            }
        };
        Ok(Deletion {
            store,
            backup_id: backup_id.map(str::to_owned),
            bytes,
        })
    }

    pub fn delete(&self, approved: &Deletion) -> Result<()> {
        let id = &approved.store.id;
        let mut current = self.preview(id, approved.backup_id.as_deref())?;
        // Pure reads only change last_used. Mutations also advance revision.
        current.store.last_used = approved.store.last_used;
        if &current != approved {
            return Err(Error::Changed);
        }
        if let Some(image) = &approved.backup_id {
            let tx = self.sql.unchecked_transaction()?;
            tx.execute(
                "DELETE FROM backups WHERE store=?1 AND image=?2",
                (id, image),
            )?;
            tx.execute(
                "INSERT INTO pending (store,image) VALUES (?1,?2)",
                (id, image),
            )?;
            self.touch(id, true)?;
            tx.commit()?;
            self.remove_pending(id, image)
        } else {
            self.sql.execute(
                "UPDATE stores SET state='deleting',generation=?2,revision=revision+1
                              WHERE id=?1",
                (id, files::new_id()),
            )?;
            self.purge(id)
        }
    }

    fn purge(&self, id: &str) -> Result<()> {
        let record = self.get(id)?;
        if record.state != "deleting" {
            return Err(Error::Inactive);
        }
        for backup in self.backups(id)? {
            files::remove(self.root, id, &backup.id)?;
        }
        files::remove(self.root, id, &record.image)?;
        self.sql
            .execute("DELETE FROM stores WHERE id=?1 AND state='deleting'", [id])?;
        Ok(())
    }

    fn remove_pending(&self, store: &str, image: &str) -> Result<()> {
        let used: bool = self.sql.query_row(
            "SELECT EXISTS(SELECT 1 FROM stores WHERE id=?1 AND image=?2)
                 OR EXISTS(SELECT 1 FROM backups WHERE store=?1 AND image=?2)",
            (store, image),
            |row| row.get(0),
        )?;
        if used {
            return Err(Error::Ownership);
        }
        files::remove(self.root, store, image)?;
        self.sql.execute(
            "DELETE FROM pending WHERE store=?1 AND image=?2",
            (store, image),
        )?;
        Ok(())
    }

    pub fn recover(&self) -> Result<()> {
        let pending = self
            .sql
            .prepare("SELECT store,image FROM pending")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let deleting = self
            .sql
            .prepare("SELECT id FROM stores WHERE state='deleting'")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut result = Ok(());
        for (store, image) in pending {
            result = result.and(self.remove_pending(&store, &image));
        }
        for id in deleting {
            result = result.and(self.purge(&id));
        }
        result
    }
}

pub(crate) struct Prepared<'a> {
    pub key: &'a StoreKey,
    pub old: Option<Record>,
    pub id: String,
    pub generation: String,
    pub image: String,
    pub version: u32,
}
