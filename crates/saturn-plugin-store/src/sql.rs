//! Plugin SQL is prepared and stepped only while the authorizer is installed.
//! Each call uses a fresh connection. No privileged statement cache is shared.
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use fallible_iterator::FallibleIterator;
use rusqlite::{
    Batch, Connection, TransactionBehavior,
    config::DbConfig::*,
    hooks::{Action, AuthAction, AuthContext, Authorization},
    limits::Limit::*,
    params_from_iter,
    types::{Value as SqlValue, ValueRef},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Error, Migration, Output, Result, Statement};

const MAX_DISK_BYTES: i64 = 64 * 1024 * 1024;
const MAX_SQL: usize = 64 * 1024;
const MAX_VALUE: usize = 128 * 1024;
pub(crate) const MAX_BYTES: usize = 1024 * 1024;
// Keep the full serialized reply within the Rune host's value boundary. A
// write returning too much data must roll back before the caller sees an error.
const MAX_REPLY: usize = 256 * 1024;
pub(crate) const MAX_ROWS: usize = 4096;
const MAX_PARAMS: usize = 256;
const MAX_STATEMENTS: usize = 64;
const MAX_VERSIONS: usize = 256;
const LEDGER: &str = "__saturn_migrations";

pub(crate) fn configure(conn: &Connection) -> Result<()> {
    for (flag, enabled) in [
        (SQLITE_DBCONFIG_ENABLE_FKEY, true),
        (SQLITE_DBCONFIG_DEFENSIVE, true),
        (SQLITE_DBCONFIG_TRUSTED_SCHEMA, false),
        (SQLITE_DBCONFIG_ENABLE_FTS3_TOKENIZER, false),
        (SQLITE_DBCONFIG_ENABLE_ATTACH_CREATE, false),
        (SQLITE_DBCONFIG_ENABLE_ATTACH_WRITE, false),
        (SQLITE_DBCONFIG_WRITABLE_SCHEMA, false),
    ] {
        if conn.set_db_config(flag, enabled)? != enabled {
            return Err(Error::Ownership);
        }
    }
    for (limit, value) in [
        (SQLITE_LIMIT_ATTACHED, 0),
        (SQLITE_LIMIT_LENGTH, MAX_VALUE as i32),
        (SQLITE_LIMIT_SQL_LENGTH, MAX_SQL as i32),
        (SQLITE_LIMIT_COLUMN, 128),
        (SQLITE_LIMIT_EXPR_DEPTH, 64),
        (SQLITE_LIMIT_COMPOUND_SELECT, 24),
        (SQLITE_LIMIT_VDBE_OP, 200_000),
        (SQLITE_LIMIT_FUNCTION_ARG, 64),
        (SQLITE_LIMIT_LIKE_PATTERN_LENGTH, 512),
        (SQLITE_LIMIT_VARIABLE_NUMBER, MAX_PARAMS as i32),
        (SQLITE_LIMIT_TRIGGER_DEPTH, 16),
        (SQLITE_LIMIT_WORKER_THREADS, 0),
    ] {
        conn.set_limit(limit, value)?;
    }
    conn.execute_batch(
        "PRAGMA cache_size=-2048; PRAGMA temp_store=FILE; PRAGMA synchronous=FULL;",
    )?;
    let size: i64 = conn.query_row("PRAGMA page_size", [], |row| row.get(0))?;
    if !(512..=65_536).contains(&size) {
        return Err(Error::Ownership);
    }
    let pages = MAX_DISK_BYTES / size;
    let actual: i64 = conn.query_row(&format!("PRAGMA max_page_count={pages}"), [], |row| {
        row.get(0)
    })?;
    if actual > pages {
        return Err(Error::Limit("database size"));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Read,
    Write,
    Migrate,
}

pub(crate) fn budget(conn: &Connection, migration: bool, cancel: Option<Arc<AtomicBool>>) {
    let (mut steps, millis) = if migration {
        (20_000, 3000)
    } else {
        (4_000, 750)
    };
    let deadline = Instant::now() + Duration::from_millis(millis);
    conn.progress_handler(
        1_000,
        Some(move || {
            steps -= 1;
            steps <= 0
                || Instant::now() > deadline
                || cancel.as_ref().is_some_and(|c| c.load(Ordering::Acquire))
        }),
    );
}

fn application_table(table: &str) -> bool {
    let table = table.to_ascii_lowercase();
    !table.starts_with("__saturn_")
        && !table.starts_with("pragma_")
        && !table.starts_with("sqlite_")
        && table != "dbstat"
}

fn allowed_function(name: &str, migrate: bool) -> bool {
    // Default deny. New SQLite extensions cannot silently enlarge this list.
    let name = name.to_ascii_lowercase();
    matches!(
        name.as_str(),
        "abs"
            | "avg"
            | "changes"
            | "char"
            | "coalesce"
            | "concat"
            | "concat_ws"
            | "count"
            | "cume_dist"
            | "current_date"
            | "current_time"
            | "current_timestamp"
            | "date"
            | "datetime"
            | "dense_rank"
            | "first_value"
            | "format"
            | "glob"
            | "group_concat"
            | "hex"
            | "if"
            | "ifnull"
            | "iif"
            | "instr"
            | "julianday"
            | "lag"
            | "last_insert_rowid"
            | "last_value"
            | "lead"
            | "length"
            | "like"
            | "likelihood"
            | "likely"
            | "lower"
            | "ltrim"
            | "max"
            | "min"
            | "nth_value"
            | "ntile"
            | "nullif"
            | "octet_length"
            | "percent_rank"
            | "printf"
            | "quote"
            | "random"
            | "randomblob"
            | "rank"
            | "replace"
            | "round"
            | "row_number"
            | "rtrim"
            | "sign"
            | "soundex"
            | "strftime"
            | "string_agg"
            | "substr"
            | "substring"
            | "sum"
            | "time"
            | "timediff"
            | "total"
            | "total_changes"
            | "trim"
            | "typeof"
            | "unicode"
            | "unhex"
            | "unixepoch"
            | "unlikely"
            | "upper"
            | "zeroblob"
            | "->"
            | "->>"
            | "json"
            | "json_array"
            | "json_array_length"
            | "json_error_position"
            | "json_extract"
            | "json_group_array"
            | "json_group_object"
            | "json_insert"
            | "json_object"
            | "json_patch"
            | "json_pretty"
            | "json_quote"
            | "json_remove"
            | "json_replace"
            | "json_set"
            | "json_type"
            | "json_valid"
    ) || (migrate
        && matches!(
            name.as_str(),
            "sqlite_rename_column"
                | "sqlite_rename_table"
                | "sqlite_rename_test"
                | "sqlite_rename_quotefix"
                | "sqlite_drop_column"
        ))
}

fn permit(ctx: AuthContext<'_>, mode: Mode) -> bool {
    use AuthAction::*;
    let migrate = mode == Mode::Migrate;
    let write = mode != Mode::Read;
    let schema = |name: &str| matches!(name, "sqlite_master" | "sqlite_temp_master");
    let table = |name: &str| {
        application_table(name) || (migrate && (schema(name) || name == "sqlite_sequence"))
    };
    match ctx.action {
        Select | Recursive => true,
        Read { table_name, .. } => table(table_name) || schema(table_name),
        Function { function_name } => allowed_function(function_name, migrate),
        Insert { table_name } | Update { table_name, .. } | Delete { table_name } => {
            write && table(table_name)
        }
        // SQLite creates this internal table for an AUTOINCREMENT key.
        CreateTable {
            table_name: "sqlite_sequence",
        } => migrate,
        CreateIndex { table_name, .. }
        | DropIndex { table_name, .. }
        | CreateTable { table_name }
        | DropTable { table_name }
        | CreateTrigger { table_name, .. }
        | DropTrigger { table_name, .. } => migrate && application_table(table_name),
        CreateView { view_name } | DropView { view_name } => {
            migrate && application_table(view_name)
        }
        AlterTable {
            database_name,
            table_name,
        } => migrate && database_name == "main" && application_table(table_name),
        Reindex { .. } => migrate,
        // Includes pragmas, explicit transactions, savepoints, file attachment,
        // virtual tables and future SQLite operations.
        _ => false,
    }
}

pub(crate) fn authorized<T>(
    conn: &Connection,
    mode: Mode,
    f: impl FnOnce() -> Result<T>,
) -> Result<T> {
    guarded(conn, mode, None, f)
}

#[derive(Default)]
struct Insertion {
    table: Option<String>,
    inserted: bool,
}

fn guarded<T>(
    conn: &Connection,
    mode: Mode,
    changes: Option<Arc<Mutex<Insertion>>>,
    f: impl FnOnce() -> Result<T>,
) -> Result<T> {
    // Two tables can assign the very same rowid in consecutive statements.
    // Observe actual inserts on the top-level target. Ignored inserts,
    // updates and WITHOUT ROWID tables must not inherit a previous ID.
    if let Some(changes) = changes.clone() {
        conn.update_hook(Some(move |action, _: &str, table: &str, _: i64| {
            if action == Action::SQLITE_INSERT {
                let mut event = changes.lock().unwrap();
                if event.table.as_deref() == Some(table) {
                    event.inserted = true;
                }
            }
        }));
    }
    conn.authorizer(Some(move |ctx: AuthContext<'_>| {
        if permit(ctx, mode) {
            if let (Some(changes), None, AuthAction::Insert { table_name }) =
                (&changes, ctx.accessor, ctx.action)
            {
                changes.lock().unwrap().table = Some(table_name.to_owned());
            }
            Authorization::Allow
        } else {
            Authorization::Deny
        }
    }));
    let result = f();
    conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    conn.update_hook(None::<fn(Action, &str, &str, i64)>);
    result
}

fn valid_sql(sql: &str) -> bool {
    !sql.trim().is_empty() && sql.len() <= MAX_SQL && !sql.contains('\0')
}

pub(crate) fn history(migrations: &[Migration]) -> Result<Vec<String>> {
    if migrations.len() > MAX_VERSIONS
        || migrations.iter().map(|m| m.sql.len()).sum::<usize>() > MAX_BYTES
    {
        return Err(Error::Limit("migration count or size"));
    }
    migrations
        .iter()
        .enumerate()
        .map(|(index, migration)| {
            if migration.version != index as u32 + 1 || !valid_sql(&migration.sql) {
                return Err(Error::Invalid(
                    "expected consecutive nonempty migrations starting at version 1",
                ));
            }
            Ok(format!("{:x}", Sha256::digest(migration.sql.as_bytes())))
        })
        .collect()
}

pub(crate) fn verify(
    conn: &Connection,
    store: &str,
    version: u32,
    hashes: Option<&[String]>,
) -> Result<()> {
    if version > MAX_VERSIONS as u32 {
        return Err(Error::Ownership);
    }
    let mut query = conn.prepare(&format!(
        "SELECT version, checksum FROM {LEDGER} ORDER BY version"
    ))?;
    let mut rows = query.query([])?;
    for expected in 0..=version {
        let row = rows.next()?.ok_or(Error::Ownership)?;
        let number: u32 = row.get(0)?;
        let checksum: String = row.get(1)?;
        if number != expected || (number == 0 && checksum != store) {
            return Err(Error::Ownership);
        }
        if number > 0 && hashes.is_some_and(|h| h.get(number as usize - 1) != Some(&checksum)) {
            return Err(Error::History(number));
        }
    }
    if rows.next()?.is_some() {
        return Err(Error::Ownership);
    }
    Ok(())
}

pub(crate) fn migrate(
    conn: &mut Connection,
    store: &str,
    prior: Option<u32>,
    migrations: &[Migration],
    hashes: &[String],
) -> Result<()> {
    budget(conn, true, None);
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(version) = prior {
        verify(&tx, store, version, Some(hashes))?;
    } else {
        tx.execute(
            &format!(
                "CREATE TABLE {LEDGER}(version INTEGER PRIMARY KEY, checksum TEXT NOT NULL) STRICT"
            ),
            [],
        )?;
        tx.execute(&format!("INSERT INTO {LEDGER} VALUES (0, ?1)"), [store])?;
    }
    for (migration, checksum) in migrations
        .iter()
        .zip(hashes)
        .skip(prior.unwrap_or(0) as usize)
    {
        let version = migration.version;
        authorized(&tx, Mode::Migrate, || {
            let mut batch = Batch::new(&tx, &migration.sql);
            let mut count = 0;
            while let Some(mut statement) = batch.next()? {
                if count >= 512 {
                    return Err(Error::Limit("statements per migration"));
                }
                statement.execute([])?;
                count += 1;
            }
            if count == 0 || tx.is_autocommit() {
                return Err(Error::Invalid("empty or aborted migration"));
            }
            Ok(())
        })
        .map_err(|error| Error::Migration {
            version,
            reason: error.to_string(),
        })?;
        tx.execute(
            &format!("INSERT INTO {LEDGER} VALUES (?1, ?2)"),
            (version, checksum),
        )?;
    }
    verify(&tx, store, migrations.len() as u32, Some(hashes))?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn param(value: &Value) -> Result<SqlValue> {
    Ok(match value {
        Value::Null => SqlValue::Null,
        Value::Bool(v) => SqlValue::Integer(i64::from(*v)),
        Value::Number(v) if v.is_i64() => SqlValue::Integer(v.as_i64().unwrap()),
        Value::Number(v) if v.is_f64() => SqlValue::Real(v.as_f64().unwrap()),
        Value::String(v) if v.len() <= MAX_VALUE => SqlValue::Text(v.clone()),
        Value::Object(o) if o.len() == 1 => {
            let encoded = o
                .get("blob")
                .and_then(Value::as_str)
                .ok_or(Error::Invalid("blob"))?;
            if encoded.len() > MAX_VALUE.div_ceil(3) * 4 {
                return Err(Error::Limit("blob"));
            }
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|_| Error::Invalid("base64 blob"))?;
            if bytes.len() > MAX_VALUE {
                return Err(Error::Limit("blob"));
            }
            SqlValue::Blob(bytes)
        }
        _ => return Err(Error::Invalid("SQLite parameter type or size")),
    })
}

fn cell(value: ValueRef<'_>) -> Result<Value> {
    Ok(match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) if f.is_finite() => Value::from(f),
        ValueRef::Real(_) => return Err(Error::Invalid("non-finite real")),
        ValueRef::Text(s) => Value::String(
            std::str::from_utf8(s)
                .map_err(|_| Error::Invalid("invalid UTF-8"))?
                .to_owned(),
        ),
        ValueRef::Blob(b) => json!({"blob": STANDARD.encode(b)}),
    })
}

pub(crate) fn validate(request: &[Statement]) -> Result<()> {
    if request.is_empty() || request.len() > MAX_STATEMENTS {
        return Err(Error::Invalid("expected 1 to 64 statements"));
    }
    let mut size = 0;
    for s in request {
        if !valid_sql(&s.sql) || s.params.len() > MAX_PARAMS {
            return Err(Error::Invalid("SQL or parameter count"));
        }
        size += s.sql.len();
        for p in &s.params {
            param(p)?;
            size += p.to_string().len();
            if size > MAX_BYTES {
                return Err(Error::Limit("transaction size"));
            }
        }
    }
    if size > MAX_BYTES {
        return Err(Error::Limit("transaction size"));
    }
    Ok(())
}

pub(crate) fn execute(conn: &Connection, mode: Mode, request: &[Statement]) -> Result<Vec<Output>> {
    validate(request)?;
    let event = Arc::new(Mutex::new(Insertion::default()));
    guarded(conn, mode, Some(event.clone()), || {
        let mut bytes = 0;
        let mut count = 0;
        let mut results = Vec::new();
        for s in request {
            *event.lock().unwrap() = Insertion::default();
            let mut batch = Batch::new(conn, &s.sql);
            let mut query = batch.next()?.ok_or(Error::Invalid("empty statement"))?;
            if batch.next()?.is_some() || query.is_explain() != 0 {
                return Err(Error::Invalid("expected a single SQL statement"));
            }
            let values = s.params.iter().map(param).collect::<Result<Vec<_>>>()?;
            let readonly = query.readonly();
            if mode == Mode::Read && !readonly {
                return Err(Error::Denied);
            }
            let columns: Vec<_> = query.column_names().into_iter().map(String::from).collect();
            for name in &columns {
                bytes += name.len() + 4;
            }
            if bytes > MAX_BYTES {
                return Err(Error::Limit("result columns"));
            }
            let mut rows = Vec::new();
            let mut cursor = query.query(params_from_iter(values))?;
            while let Some(row) = cursor.next()? {
                count += 1;
                if count > MAX_ROWS {
                    return Err(Error::Limit("result rows"));
                }
                let mut values = Vec::with_capacity(columns.len());
                for i in 0..columns.len() {
                    let value = cell(row.get_ref(i)?)?;
                    bytes += value.to_string().len() + 1;
                    if bytes > MAX_BYTES {
                        return Err(Error::Limit("result bytes"));
                    }
                    values.push(value);
                }
                rows.push(values);
            }
            let changes = if readonly { 0 } else { conn.changes() };
            let id = conn.last_insert_rowid();
            let last_insert_id = (changes > 0 && event.lock().unwrap().inserted).then_some(id);
            results.push(Output {
                columns,
                rows,
                changes,
                last_insert_id,
            });
        }
        if mode == Mode::Write
            && serde_json::to_vec(&results)
                .map_err(|_| Error::Invalid("result encoding"))?
                .len()
                > MAX_REPLY
        {
            return Err(Error::Limit("serialized transaction reply"));
        }
        Ok(results)
    })
}
