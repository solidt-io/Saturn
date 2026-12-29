//! A connection belongs to a single explicit user grant. The worker holds
//! an open read-only file and accepts only SQL from the current buffer.
use anyhow::{Context, Result, ensure};
use fallible_iterator::FallibleIterator;
use rune_ui::Waker;
use rusqlite::{
    Batch, Connection, OpenFlags,
    config::DbConfig,
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit,
    types::ValueRef,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    time::{Duration, Instant},
};

const MAX_ENTRIES: usize = 512;
const MAX_ROWS: usize = 10_000;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_VALUE: usize = 1024;
const TIMEOUT: Duration = Duration::from_secs(8);
pub const MAX_SQL: usize = 256 * 1024;

#[derive(Debug)]
pub struct Relation {
    pub name: String,
    pub kind: String,
    pub fields: Vec<(String, String)>,
}

#[derive(Debug)]
pub struct Grid {
    pub names: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub truncated: bool,
    pub elapsed: Duration,
}

pub enum Response {
    Ready(Result<Vec<Relation>, String>),
    Results(Result<Grid, String>),
}

pub struct Link {
    pub name: String,
    input: SyncSender<String>,
    output: Receiver<Response>,
    cancel: Arc<AtomicBool>,
}

impl Link {
    pub fn connect(path: PathBuf, wake: Waker) -> Result<Self> {
        let name = path.display().to_string();
        let (input, requests) = mpsc::sync_channel::<String>(1);
        let (responses, output) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        std::thread::Builder::new()
            .name("saturn-sql".into())
            .spawn(move || {
                let send = |response| {
                    let sent = responses.send(response).is_ok();
                    if sent {
                        wake()
                    }
                    sent
                };
                let (db, schema) = match open(&path, &stop) {
                    Ok(data) => data,
                    Err(e) => {
                        send(Response::Ready(Err(format!("{e:#}"))));
                        return;
                    }
                };
                if !send(Response::Ready(Ok(schema))) {
                    return;
                }
                while let Ok(sql) = requests.recv() {
                    let result = query(&db, &sql, &stop).map_err(|e| {
                        if stop.load(Ordering::Acquire) {
                            "Query cancelled".into()
                        } else {
                            format!("{e:#}").chars().take(1024).collect()
                        }
                    });
                    if !send(Response::Results(result)) {
                        break;
                    }
                }
            })?;
        Ok(Self {
            name,
            input,
            output,
            cancel,
        })
    }

    pub fn execute(&self, sql: String) -> Result<()> {
        ensure!(sql.len() <= MAX_SQL, "Selection exceeds 256 KiB");
        self.cancel.store(false, Ordering::Release);
        self.input
            .try_send(sql)
            .map_err(|_| anyhow::anyhow!("Connection busy or closed"))
    }

    pub fn poll(&self) -> Option<Response> {
        self.output.try_recv().ok()
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release)
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.cancel()
    }
}

fn guard(db: &Connection, cancel: &Arc<AtomicBool>) {
    let stop = cancel.clone();
    let deadline = Instant::now() + TIMEOUT;
    db.progress_handler(
        1_000,
        Some(move || stop.load(Ordering::Acquire) || Instant::now() >= deadline),
    );
}

fn allow(ctx: AuthContext<'_>) -> Authorization {
    match ctx.action {
        AuthAction::Select | AuthAction::Recursive => Authorization::Allow,
        AuthAction::Read { .. } if ctx.database_name == Some("main") => Authorization::Allow,
        AuthAction::Function { function_name }
            if !matches!(
                function_name.to_ascii_lowercase().as_str(),
                "load_extension" | "readfile" | "writefile" | "fts3_tokenizer"
            ) =>
        {
            Authorization::Allow
        }
        _ => Authorization::Deny,
    }
}

fn open(path: &Path, cancel: &Arc<AtomicBool>) -> Result<(Connection, Vec<Relation>)> {
    ensure!(
        path.is_absolute(),
        "Enter an absolute path on this computer"
    );
    ensure!(
        path.symlink_metadata()?.is_file(),
        "Choose a regular SQLite file"
    );
    let path = path.canonicalize()?;
    let paths = saturn_base::paths::paths();
    for dir in [paths.config, paths.state, paths.data.join("plugin-stores")] {
        if let Ok(dir) = dir.canonicalize() {
            ensure!(
                !path.starts_with(&dir),
                "Saturn’s private files cannot be opened here"
            );
        }
    }
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_millis(250))?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-4096;")?;
    for (limit, size) in [
        (Limit::SQLITE_LIMIT_ATTACHED, 0),
        (Limit::SQLITE_LIMIT_SQL_LENGTH, MAX_SQL as i32),
        (Limit::SQLITE_LIMIT_LENGTH, 2 * 1024 * 1024),
        (Limit::SQLITE_LIMIT_COLUMN, 256),
        (Limit::SQLITE_LIMIT_EXPR_DEPTH, 80),
        (Limit::SQLITE_LIMIT_VDBE_OP, 100_000),
        (Limit::SQLITE_LIMIT_VARIABLE_NUMBER, 64),
        (Limit::SQLITE_LIMIT_COMPOUND_SELECT, 32),
    ] {
        db.set_limit(limit, size)?;
    }
    guard(&db, cancel);
    let mut schema = vec![];
    let mut names = db.prepare(
        "SELECT name,type FROM sqlite_schema WHERE type IN ('table','view')
        AND name NOT LIKE 'sqlite_%' ORDER BY name LIMIT ?1",
    )?;
    let mut columns =
        db.prepare("SELECT name,type FROM pragma_table_xinfo(?1) WHERE hidden!=1 ORDER BY cid")?;
    let mut tables = names.query([MAX_ENTRIES as i64])?;
    let mut available = MAX_BYTES;
    while let Some(row) = tables.next()? {
        ensure!(!cancel.load(Ordering::Acquire), "Connection cancelled");
        let name: String = row.get(0)?;
        let kind = row.get(1)?;
        available = available.saturating_sub(name.len());
        let mut fields = vec![];
        let mut rows = columns.query([&name])?;
        while let Some(field) = rows.next()? {
            let name: String = field.get(0)?;
            let ty: String = field.get(1)?;
            available = available.saturating_sub(name.len() + ty.len() + 64);
            ensure!(available > 0, "Schema exceeds 8 MiB");
            fields.push((name, ty));
        }
        schema.push(Relation { name, kind, fields });
    }
    drop((tables, columns));
    drop(names);
    db.authorizer(Some(allow));
    Ok((db, schema))
}

fn cell(value: ValueRef<'_>) -> Option<String> {
    Some(match value {
        ValueRef::Null => return None,
        ValueRef::Integer(n) => n.to_string(),
        ValueRef::Real(n) => n.to_string(),
        ValueRef::Blob(bytes) => format!("Blob · {} B", bytes.len()),
        ValueRef::Text(bytes) => {
            let mut s = String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_VALUE)]).into_owned();
            if bytes.len() > MAX_VALUE {
                s.push('…')
            }
            s
        }
    })
}

fn query(db: &Connection, sql: &str, cancel: &Arc<AtomicBool>) -> Result<Grid> {
    let start = Instant::now();
    ensure!(!cancel.load(Ordering::Acquire), "Query cancelled");
    ensure!(
        sql.len() <= MAX_SQL && !sql.contains('\0'),
        "Invalid SQL input"
    );
    guard(db, cancel);
    let mut batch = Batch::new(db, sql);
    let mut stmt = batch.next()?.context("Select a SQL statement")?;
    ensure!(batch.next()?.is_none(), "Run one statement at a time");
    ensure!(
        stmt.readonly() && stmt.column_count() > 0,
        "Only read-only queries are allowed"
    );
    let names = stmt
        .column_names()
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let mut bytes = names.iter().map(String::len).sum::<usize>();
    let mut rows = vec![];
    let mut read = stmt.query([])?;
    let mut truncated = false;
    while let Some(row) = read.next()? {
        ensure!(!cancel.load(Ordering::Acquire), "Query cancelled");
        ensure!(start.elapsed() < TIMEOUT, "Query timed out after 8 s");
        if rows.len() == MAX_ROWS {
            truncated = true;
            break;
        }
        let mut fields = Vec::with_capacity(names.len());
        for i in 0..names.len() {
            let value = cell(row.get_ref(i)?);
            bytes += value.as_ref().map_or(0, String::len) + std::mem::size_of::<Option<String>>();
            fields.push(value);
        }
        if bytes > MAX_BYTES {
            truncated = true;
            break;
        }
        rows.push(fields);
    }
    Ok(Grid {
        names,
        rows,
        truncated,
        elapsed: start.elapsed(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Result<(tempfile::TempDir, PathBuf)> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("development.db");
        Connection::open(&path)?.execute_batch(
            "CREATE TABLE tasks(id INTEGER PRIMARY KEY, title TEXT);
        INSERT INTO tasks VALUES(1,'dansk æøå');CREATE VIEW open_items AS SELECT * FROM tasks;",
        )?;
        Ok((dir, path))
    }
    #[test]
    fn private_open_is_read_only_scoped_and_limits_results() -> Result<()> {
        let (_dir, path) = fixture()?;
        let cancelled = Arc::default();
        let (db, schema) = open(&path, &cancelled)?;
        assert_eq!(schema.len(), 2);
        assert_eq!(schema[1].fields[1].0, "title");
        let grid = query(&db, "select *,null from open_items;", &cancelled)?;
        assert_eq!(grid.rows[0][1].as_deref(), Some("dansk æøå"));
        assert_eq!(grid.rows[0][2], None);
        for sql in [
            "insert into tasks values(2,'no')",
            "DROP TABLE tasks",
            "pragma database_list",
            "ATTACH ':memory:' AS other",
            "VACUUM INTO 'x'",
            "SELECT load_extension('x')",
            "SELECT 1; SELECT 2",
            "SELECT randomblob(3000000)",
        ] {
            assert!(
                query(&db, sql, &cancelled).is_err(),
                "unexpectedly accepted {sql}"
            )
        }
        let large = query(
            &db,
            "WITH RECURSIVE items(x) AS (VALUES(0) UNION ALL SELECT x+1 FROM items WHERE x<20000) SELECT * FROM items",
            &cancelled,
        )?;
        assert!(large.truncated && large.rows.len() == MAX_ROWS);
        Ok(())
    }

    #[test]
    fn cancels_running_query_and_reuses_same_grant_once() -> Result<()> {
        let (_dir, path) = fixture()?;
        let link = Link::connect(path, Arc::new(|| {}))?;
        let response = || link.output.recv_timeout(Duration::from_secs(3));
        assert!(matches!(response()?, Response::Ready(Ok(_))));
        link.execute("WITH RECURSIVE items(x) AS (VALUES(0) UNION ALL SELECT x+1 FROM items) SELECT sum(x) FROM items".into())?;
        link.cancel();
        assert!(matches!(response()?, Response::Results(Err(_))));
        link.execute("select 1".into())?;
        assert!(matches!(response()?, Response::Results(Ok(_))));
        Ok(())
    }
}
