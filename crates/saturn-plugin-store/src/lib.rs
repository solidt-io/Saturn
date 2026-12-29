//! Private, revocable SQLite stores for Saturn plugins.
//!
//! The trusted host resolves package identity, grants, scope and migration files.
//! Scripts only receive bound operations on a [Database]. They cannot supply
//! store IDs, storage paths, grants, lifecycle operations or migration SQL.
#![forbid(unsafe_code)]

mod catalog;
mod error;
mod files;
mod sql;
mod store;
#[cfg(test)]
mod tests;
mod transfer;

pub use error::{Error, Result};
pub use store::{Database, GRANT, Storage};
pub use transfer::{Export, Format, ImportConflict, ImportPreview, ImportTarget};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// All fields are chosen or verified by the host. A package name alone never
/// identifies a database, even after an uninstall.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
pub struct StoreKey {
    pub plugin: String,
    pub identity: String,
    pub machine: String,
    pub workspace: String,
    pub name: String,
}

/// Consecutively numbered, starting at one. File contents are hashed verbatim.
#[derive(Debug, Clone)]
pub struct Migration {
    pub version: u32,
    pub sql: String,
}

/// A single statement with positional SQLite parameters. Blobs use an object
/// containing a single "blob" key with a base64 string.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    pub sql: String,
    #[serde(default)]
    pub params: Vec<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Output {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub changes: u64,
    pub last_insert_id: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
pub struct Backup {
    pub id: String,
    pub version: u32,
    pub created: i64,
    pub bytes: u64,
}

/// All timestamps are Unix milliseconds. Bytes include backups and sidecars.
#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StoreInfo {
    pub id: String,
    pub plugin: String,
    pub identity: String,
    pub machine: String,
    pub workspace: String,
    pub name: String,
    pub state: String,
    pub version: u32,
    pub bytes: u64,
    pub last_used: i64,
    pub backups: Vec<Backup>,
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// A confirmation binds the exact affected store, backups and revision.
#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Deletion {
    pub store: StoreInfo,
    pub backup_id: Option<String>,
    pub bytes: u64,
}
