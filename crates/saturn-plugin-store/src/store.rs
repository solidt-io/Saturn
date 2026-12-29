use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use rusqlite::{Connection, TransactionBehavior};
use tokio::sync::Semaphore;

use crate::{
    Backup, Deletion, Error, Migration, Output, Result, Statement, StoreInfo, StoreKey,
    catalog::{Catalog, Prepared},
    files, sql,
};

pub const GRANT: &str = "storage.sqlite";

/// Trusted host interface. Never expose this object through the scripting VM.
#[derive(Clone)]
pub struct Storage {
    root: Arc<PathBuf>,
    requests: Arc<Semaphore>,
}

/// Revocable authority over exactly one store generation. Clones do not keep
/// SQLite files open. On each operation the catalog checks the generation.
#[derive(Clone)]
pub struct Database {
    owner: Storage,
    id: String,
    generation: String,
}

fn validate(key: &StoreKey, granted: bool) -> Result<()> {
    if !granted {
        return Err(Error::Denied);
    }
    for value in [
        &key.plugin,
        &key.identity,
        &key.machine,
        &key.workspace,
        &key.name,
    ] {
        if value.trim().is_empty() || value.len() > 1024 || value.chars().any(char::is_control) {
            return Err(Error::Invalid("store identity or scope"));
        }
    }
    if key.name.len() > 96
        || !key
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
        || matches!(key.name.as_str(), "." | "..")
    {
        return Err(Error::Invalid("logical database name"));
    }
    Ok(())
}

impl Storage {
    /// Pass a dedicated local directory outside install, sync and source trees.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = files::init(root.as_ref())?;
        Catalog::open(&root, true, true)?;
        Ok(Self {
            root: Arc::new(root),
            requests: Arc::new(Semaphore::new(8)),
        })
    }

    pub(crate) fn catalog(&self, exclusive: bool) -> Result<Catalog<'_>> {
        Catalog::open(&self.root, exclusive, false)
    }

    /// The caller has verified the identity and current grant. This method
    /// cannot create a store, change its state or run a migration.
    pub fn active(&self, key: &StoreKey, granted: bool) -> Result<Database> {
        validate(key, granted)?;
        let catalog = self.catalog(false)?;
        let record = catalog.find(key)?.ok_or(Error::NotFound)?;
        if record.state != "active" {
            return Err(Error::Inactive);
        }
        Ok(Database {
            owner: self.clone(),
            id: record.id,
            generation: record.generation,
        })
    }

    /// Explicit install, enable or upgrade. Idempotent on a matching active
    /// store. Use [Self::active] on ordinary script reloads and view mounts.
    pub fn activate(
        &self,
        key: StoreKey,
        migrations: &[Migration],
        granted: bool,
    ) -> Result<Database> {
        let mut databases = self.apply(&[(&key, migrations)], &[], &[], granted)?;
        databases.pop().ok_or(Error::NotFound)
    }

    /// Publish all logical databases of a package together, in input order.
    /// No replacement is visible if any migration or history check fails.
    pub fn activate_all(
        &self,
        set: &[(StoreKey, Vec<Migration>)],
        granted: bool,
    ) -> Result<Vec<Database>> {
        self.transition(set, &[], &[], granted)
    }

    /// Apply a profile change atomically. Grant revocations and removals share
    /// the same commit point as schema changes. The two ID lists must be
    /// disjoint and must not include any store in the activation set.
    pub fn transition(
        &self,
        set: &[(StoreKey, Vec<Migration>)],
        disable: &[&str],
        uninstall: &[&str],
        granted: bool,
    ) -> Result<Vec<Database>> {
        if set.len() > 1024 {
            return Err(Error::Limit("databases per activation"));
        }
        let borrowed: Vec<_> = set.iter().map(|(k, m)| (k, m.as_slice())).collect();
        self.apply(&borrowed, disable, uninstall, granted)
    }

    fn apply(
        &self,
        set: &[(&StoreKey, &[Migration])],
        disable: &[&str],
        uninstall: &[&str],
        granted: bool,
    ) -> Result<Vec<Database>> {
        let mut revoked = HashSet::new();
        for &id in disable.iter().chain(uninstall) {
            if !revoked.insert(id) {
                return Err(Error::Invalid("duplicate store revocation"));
            }
        }
        let mut keys = HashSet::new();
        for (key, _) in set {
            validate(key, granted)?;
            if !keys.insert(*key) {
                return Err(Error::Invalid("duplicate store"));
            }
        }
        self.lifecycle(|catalog| {
            let mut plans = Vec::new();
            for &(key, migrations) in set {
                let hashes = sql::history(migrations)?;
                let version = migrations.len() as u32;
                let old = catalog.find(key)?;
                let mut generation = files::new_id();
                let id = old
                    .as_ref()
                    .map(|r| r.id.clone())
                    .unwrap_or_else(files::new_id);
                if revoked.contains(id.as_str()) {
                    return Err(Error::Invalid(
                        "store cannot be activated and revoked together",
                    ));
                }
                let source = old
                    .as_ref()
                    .map(|r| catalog.current(r, Some(&hashes)))
                    .transpose()?;
                let image = match old.as_ref() {
                    Some(r) if r.version == version => {
                        if r.state == "active" {
                            generation = r.generation.clone();
                        }
                        r.image.clone()
                    }
                    _ => {
                        let (image, mut next) = catalog.stage(&id, source.as_ref())?;
                        sql::migrate(
                            &mut next,
                            &id,
                            old.as_ref().map(|r| r.version),
                            migrations,
                            &hashes,
                        )?;
                        image
                    }
                };
                plans.push(Prepared {
                    key,
                    old,
                    id,
                    generation,
                    image,
                    version,
                });
            }
            catalog.publish(&plans, disable, uninstall)?;
            Ok(plans
                .into_iter()
                .map(|p| Database {
                    owner: self.clone(),
                    id: p.id,
                    generation: p.generation,
                })
                .collect())
        })
    }

    fn lifecycle<T>(&self, f: impl FnOnce(&Catalog<'_>) -> Result<T>) -> Result<T> {
        let catalog = self.catalog(true)?;
        let result = f(&catalog);
        if result.is_err() {
            // Preserve the most useful diagnostic. Interrupted cleanup stays
            // journaled and is retried on the next open.
            let _ = catalog.recover();
        }
        result
    }

    pub fn list(&self) -> Result<Vec<StoreInfo>> {
        self.catalog(false)?.list()
    }

    pub fn disable(&self, id: &str) -> Result<()> {
        self.disable_all(&[id])
    }

    pub fn disable_all(&self, ids: &[&str]) -> Result<()> {
        self.transition(&[], ids, &[], false).map(drop)
    }

    pub fn uninstall(&self, id: &str) -> Result<()> {
        self.uninstall_all(&[id])
    }

    pub fn uninstall_all(&self, ids: &[&str]) -> Result<()> {
        self.transition(&[], &[], ids, false).map(drop)
    }

    pub fn backup(&self, id: &str) -> Result<Backup> {
        self.lifecycle(|catalog| catalog.backup(id))
    }

    pub fn restore(&self, id: &str, backup_id: &str) -> Result<()> {
        self.lifecycle(|catalog| catalog.restore(id, backup_id))
    }

    /// Require the owner-reviewed revision and an inactive store under the
    /// same exclusive lease used to perform the restore.
    pub fn restore_if_current(&self, id: &str, backup_id: &str, revision: u64) -> Result<()> {
        self.lifecycle(|catalog| {
            let record = catalog.available(id)?;
            if record.state == "active" || record.revision != revision {
                return Err(Error::Changed);
            }
            catalog.restore(id, backup_id)
        })
    }

    pub fn preview_delete(&self, id: &str) -> Result<Deletion> {
        self.catalog(true)?.preview(id, None)
    }

    pub fn preview_delete_backup(&self, id: &str, backup_id: &str) -> Result<Deletion> {
        self.catalog(true)?.preview(id, Some(backup_id))
    }

    /// The trusted host must obtain explicit owner confirmation for the
    /// preview. Its identity, selection and revision are rechecked under lock.
    pub fn delete(&self, approved: &Deletion) -> Result<()> {
        self.catalog(true)?.delete(approved)
    }

    pub fn retry_pending(&self) -> Result<()> {
        self.catalog(true)?.recover()
    }
}

impl Database {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn access<T>(
        &self,
        commit: bool,
        cancel: Option<Arc<AtomicBool>>,
        f: impl FnOnce(&Connection, u64) -> Result<T>,
    ) -> Result<T> {
        let catalog = self.owner.catalog(false)?;
        let record = catalog.available(&self.id)?;
        if record.state != "active" || record.generation != self.generation {
            return Err(Error::Inactive);
        }
        let mut db = catalog.current(&record, None)?;
        sql::budget(&db, false, cancel.clone());
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // A concurrent writer may have committed between checking the grant
        // and acquiring the database transaction. Read the preview revision
        // only after the write lock is ours.
        let revision = catalog.get(&self.id)?.revision;
        let result = f(&tx, revision)?;
        if tx.is_autocommit() {
            return Err(Error::Invalid("aborted transaction"));
        }
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(Error::Limit("operation cancelled"));
        }
        if commit {
            // Invalidate prior deletion/import previews before making changes
            // durable. An ambiguous crash can only require a new preview.
            catalog.touch(&self.id, tx.total_changes() > 0)?;
            tx.commit()?;
        } else {
            tx.rollback()?;
        }
        Ok(result)
    }

    /// Blocking API for a storage worker. A result limit or constraint error
    /// rolls back the complete batch, including writes preceding the failure.
    pub fn transaction(&self, request: &[Statement]) -> Result<Vec<Output>> {
        self.access(true, None, |conn, _| {
            sql::execute(conn, sql::Mode::Write, request)
        })
    }

    /// Bounded async interface. No SQLite work runs on the UI or Tokio worker.
    /// Dropping the request signals cancellation before commit.
    pub async fn run(&self, request: Vec<Statement>) -> Result<Vec<Output>> {
        self.run_with(request, sql::Mode::Write).await
    }

    /// Enforce read-only access for automatic view queries at the SQLite boundary.
    pub async fn read(&self,request:Vec<Statement>)->Result<Vec<Output>>{
        self.run_with(request,sql::Mode::Read).await
    }

    async fn run_with(&self, request:Vec<Statement>,mode:sql::Mode)->Result<Vec<Output>>{
        let permit = self
            .owner
            .requests
            .clone()
            .try_acquire_owned()
            .map_err(|_| Error::Busy)?;
        let db = self.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let _guard = Cancel(cancel.clone());
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if cancel.load(Ordering::Acquire) {
                return Err(Error::Limit("operation cancelled"));
            }
            db.access(mode==sql::Mode::Write, Some(cancel), |conn, _| {
                sql::execute(conn, mode, &request)
            })
        })
        .await
        .map_err(|_| Error::Busy)?
    }
}

struct Cancel(Arc<AtomicBool>);

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
