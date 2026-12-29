//! The only paths below the host-supplied root are fixed catalog names or
//! canonical UUIDs. Cleanup never traverses a directory or follows symlinks.
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
};
use uuid::Uuid;

use crate::{Error, Result, sql};

const SIDECARS: [&str; 4] = ["-wal", "-shm", "-journal", ""];

pub(crate) fn new_id() -> String {
    Uuid::new_v4().simple().to_string()
}

fn validate(id: &str) -> Result<()> {
    if id.len() != 32
        || !id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return Err(Error::Ownership);
    }
    Ok(())
}

fn private_dir(path: &Path, create: bool) -> Result<bool> {
    if create {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(path) {
            Ok(()) => (),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o022 != 0 {
                    return Err(Error::Ownership);
                }
            }
            Ok(true)
        }
        Err(e) if !create && e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
        _ => Err(Error::Ownership),
    }
}

pub(crate) fn init(path: &Path) -> Result<PathBuf> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    private_dir(path, true)?;
    Ok(path.canonicalize()?)
}

fn check_file(path: &Path) -> Result<Option<u64>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    return Err(Error::Ownership);
                }
            }
            Ok(Some(meta.len()))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
        _ => Err(Error::Ownership),
    }
}

fn options() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    options.read(true).write(true);
    options
}

/// All SQL connections hold a shared lease. Lifecycle operations, including
/// publishing a set of migrated databases, take an exclusive lease instead.
/// The OS drops the lease even on abnormal termination of an owning process.
pub(crate) fn lock(root: &Path, exclusive: bool) -> Result<File> {
    if !private_dir(root, false)? {
        return Err(Error::Ownership);
    }
    let path = root.join("catalog.lock");
    check_file(&path)?;
    let guard = options().create(true).open(path)?;
    let deadline = Instant::now() + Duration::from_millis(if exclusive { 3500 } else { 350 });
    loop {
        let lock = if exclusive {
            guard.try_lock()
        } else {
            guard.try_lock_shared()
        };
        match lock {
            Ok(()) => return Ok(guard),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(TryLockError::WouldBlock) => return Err(Error::Busy),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

fn open_sqlite(dir: &Path, name: &str, create: bool) -> Result<Connection> {
    let path = dir.join(name);
    for suffix in SIDECARS {
        let file = check_file(&dir.join(format!("{name}{suffix}")))?;
        if (create && file.is_some()) || (!create && suffix.is_empty() && file.is_none()) {
            return Err(Error::Ownership);
        }
    }
    if create {
        options().create_new(true).open(&path)?;
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_PRIVATE_CACHE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_millis(300))?;
    Ok(conn)
}

pub(crate) fn catalog(root: &Path, init: bool) -> Result<Connection> {
    let name = "catalog.sqlite";
    let create = init && check_file(&root.join(name))?.is_none();
    let conn = open_sqlite(root, name, create)?;
    conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")?;
    Ok(conn)
}

fn location(root: &Path, store: &str, file: &str) -> Result<(PathBuf, String)> {
    validate(store)?;
    validate(file)?;
    Ok((root.join(store), format!("{file}.sqlite")))
}

pub(crate) fn image(root: &Path, store: &str, file: &str, create: bool) -> Result<Connection> {
    let (dir, name) = location(root, store, file)?;
    if !private_dir(&dir, create)? {
        return Err(Error::Ownership);
    }
    let db = open_sqlite(&dir, &name, create)?;
    sql::configure(&db)?;
    Ok(db)
}

pub(crate) fn copy(from: &Connection, to: &mut Connection) -> Result<()> {
    // SQLite's backup API includes committed WAL data. A single step never
    // sleeps waiting for some other connection to finish a transaction.
    match Backup::new(from, to)?.step(-1)? {
        StepResult::Done => Ok(()),
        _ => Err(Error::Busy),
    }
}

pub(crate) fn bytes(root: &Path, store: &str, file: &str) -> Result<u64> {
    let (dir, name) = location(root, store, file)?;
    let mut total = 0;
    if private_dir(&dir, false)? {
        for suffix in SIDECARS {
            total += check_file(&dir.join(format!("{name}{suffix}")))?.unwrap_or_default();
        }
    }
    Ok(total)
}

pub(crate) fn remove(root: &Path, store: &str, file: &str) -> Result<()> {
    let (dir, name) = location(root, store, file)?;
    if !private_dir(&dir, false)? {
        return Ok(());
    }
    // Validate the entire image before removing any member. A later retry
    // accepts already-removed sidecars after an interrupted purge.
    bytes(root, store, file)?;
    for suffix in SIDECARS {
        let path = dir.join(format!("{name}{suffix}"));
        if check_file(&path)?.is_some() {
            fs::remove_file(path)?;
        }
    }
    match fs::remove_dir(dir) {
        Ok(()) => Ok(()),
        Err(e) if matches!(e.kind(), ErrorKind::DirectoryNotEmpty | ErrorKind::NotFound) => Ok(()),
        Err(e) => Err(e.into()),
    }
}
