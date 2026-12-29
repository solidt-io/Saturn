//! Portable record transfer. The host chooses a mutually supported format
//! and checks the user's preview. The target supplies a column map. A data
//! file contains neither executable SQL nor a destination path.
use std::collections::{BTreeMap, HashSet};

use rusqlite::{Connection, ErrorCode, params_from_iter};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{Database, Error, Result, Statement, Storage, sql};

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Format {
    pub name: String,
    pub version: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Export {
    pub format: Format,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ImportTarget {
    pub format: Format,
    pub table: String,
    /// Portable field name to destination column name.
    pub fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ImportConflict {
    /// One-based portable record index. Zero denotes the complete set.
    pub row: usize,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportPreview {
    pub store: String,
    pub format: Format,
    pub records: usize,
    pub before: usize,
    pub after: usize,
    pub skipped_fields: Vec<String>,
    pub conflicts: Vec<ImportConflict>,
    pub revision: u64,
    pub fingerprint: String,
}

fn name(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

impl Export {
    fn validate(&self) -> Result<()> {
        if !name(&self.format.name)
            || self.format.version == 0
            || self.columns.is_empty()
            || self.columns.len() > 128
        {
            return Err(Error::Invalid("export format or column count"));
        }
        let mut fields = HashSet::new();
        if self
            .columns
            .iter()
            .any(|column| !name(column) || !fields.insert(column))
        {
            return Err(Error::Invalid("duplicate or invalid export column"));
        }
        if self.rows.len() > sql::MAX_ROWS {
            return Err(Error::Limit("export rows"));
        }
        let mut size = 0;
        for row in &self.rows {
            if row.len() != self.columns.len() {
                return Err(Error::Invalid("inconsistent export row width"));
            }
            for value in row {
                sql::param(value)?;
                size += value.to_string().len() + 1;
                if size > sql::MAX_BYTES {
                    return Err(Error::Limit("export bytes"));
                }
            }
        }
        Ok(())
    }

    fn query(conn: &Connection, format: &Format, query: &Statement) -> Result<Self> {
        let result = sql::execute(conn, sql::Mode::Read, std::slice::from_ref(query))?.remove(0);
        let export = Self {
            format: format.clone(),
            columns: result.columns,
            rows: result.rows,
        };
        export.validate()?;
        Ok(export)
    }
}

impl Storage {
    /// The owner may export retained data without running the removed plugin.
    pub fn export(&self, id: &str, format: &Format, query: &Statement) -> Result<Export> {
        let catalog = self.catalog(false)?;
        let record = catalog.available(id)?;
        let conn = catalog.current(&record, None)?;
        sql::budget(&conn, false, None);
        let data = Export::query(&conn, format, query)?;
        catalog.touch(id, false)?;
        Ok(data)
    }
}

impl Database {
    pub fn export(&self, format: &Format, query: &Statement) -> Result<Export> {
        self.access(true, None, |conn, _| Export::query(conn, format, query))
    }

    /// Apply exactly the proposed INSERTs, including constraints and triggers,
    /// in a transaction which is always rolled back.
    pub fn preview_import(&self, export: &Export, target: &ImportTarget) -> Result<ImportPreview> {
        self.transfer(export, target, None)
    }

    /// A failed import rolls the full transaction back. A successful one
    /// leaves the source untouched. Switching providers is a separate choice.
    pub fn import(
        &self,
        export: &Export,
        target: &ImportTarget,
        approved: &ImportPreview,
    ) -> Result<usize> {
        Ok(self.transfer(export, target, Some(approved))?.records)
    }

    fn transfer(
        &self,
        export: &Export,
        target: &ImportTarget,
        approved: Option<&ImportPreview>,
    ) -> Result<ImportPreview> {
        export.validate()?;
        if export.format != target.format {
            return Err(Error::Invalid("incompatible transfer format or version"));
        }
        if !name(&target.table)
            || target.fields.is_empty()
            || target.fields.len() > export.columns.len()
        {
            return Err(Error::Invalid("import target"));
        }
        let mut indices = Vec::new();
        let mut seen = HashSet::new();
        let mut columns = Vec::new();
        for (field, column) in &target.fields {
            if !name(column) || !seen.insert(column.to_ascii_lowercase()) {
                return Err(Error::Invalid("invalid or duplicate destination column"));
            }
            let index = export
                .columns
                .iter()
                .position(|v| v == field)
                .ok_or(Error::Invalid("missing portable field"))?;
            indices.push(index);
            columns.push(quote(column));
        }
        let skipped_fields = export
            .columns
            .iter()
            .filter(|c| !target.fields.contains_key(*c))
            .cloned()
            .collect();
        let json =
            serde_json::to_vec(&(export, target)).map_err(|_| Error::Invalid("export encoding"))?;
        let fingerprint = format!("{:x}", Sha256::digest(json));
        self.access(approved.is_some(), None, |conn, revision| {
            if let Some(preview) = approved {
                if preview.store != self.id()
                    || preview.fingerprint != fingerprint
                    || preview.revision != revision
                {
                    return Err(Error::Changed);
                }
                if !preview.conflicts.is_empty() {
                    return Err(Error::Conflict);
                }
            }
            let table = quote(&target.table);
            let placeholders = vec!["?"; columns.len()].join(",");
            let insert = format!(
                "INSERT OR ABORT INTO {table} ({}) VALUES ({placeholders})",
                columns.join(",")
            );
            let count = format!("SELECT count(*) FROM {table}");
            let mut conflicts = Vec::new();
            let (before, after): (usize, usize) = sql::authorized(conn, sql::Mode::Write, || {
                let mut stmt = conn.prepare(&insert)?;
                let before = conn.query_row(&count, [], |r| r.get(0))?;
                for (idx, row) in export.rows.iter().enumerate() {
                    let values = indices
                        .iter()
                        .map(|&i| sql::param(&row[i]))
                        .collect::<Result<Vec<_>>>()?;
                    let reason = match stmt.execute(params_from_iter(values)) {
                        Ok(1) => continue,
                        Ok(_) => "Expected one inserted record".to_string(),
                        Err(e)
                            if e.sqlite_error_code() == Some(ErrorCode::ConstraintViolation)
                                && !conn.is_autocommit() =>
                        {
                            Error::from(e).to_string()
                        }
                        Err(e) => return Err(e.into()),
                    };
                    conflicts.push(ImportConflict {
                        row: idx + 1,
                        reason,
                    });
                }
                let after = conn.query_row(&count, [], |r| r.get(0))?;
                Ok((before, after))
            })?;
            if after != before + export.rows.len() - conflicts.len() {
                conflicts.push(ImportConflict {
                    row: 0,
                    reason: "Destination count did not match".to_string(),
                });
            }
            if conn.prepare("PRAGMA foreign_key_check")?.exists([])? {
                conflicts.push(ImportConflict {
                    row: 0,
                    reason: "Unresolved foreign key".to_string(),
                });
            }
            let preview = ImportPreview {
                store: self.id().to_owned(),
                format: export.format.clone(),
                records: export.rows.len(),
                before,
                after,
                skipped_fields,
                conflicts,
                revision,
                fingerprint,
            };
            if let Some(approved) = approved {
                if !preview.conflicts.is_empty() {
                    return Err(Error::Conflict);
                }
                if approved != &preview {
                    return Err(Error::Changed);
                }
            }
            Ok(preview)
        })
    }
}
