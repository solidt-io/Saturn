use rusqlite::ErrorCode;
use serde::Serialize;

pub type Result<T> = std::result::Result<T, Error>;

/// Stable error categories. Never forward a SQLite path or the full query.
#[derive(Debug, thiserror::Error, Serialize)]
#[serde(rename_all = "camelCase", tag = "code", content = "detail")]
pub enum Error {
    #[error("storage.sqlite permission required")]
    Denied,
    #[error("Plugin database handle is disabled or obsolete")]
    Inactive,
    #[error("Unknown plugin database or backup")]
    NotFound,
    #[error("The store or requested operation changed. Preview again")]
    Changed,
    #[error("Storage busy. Please retry")]
    Busy,
    #[error("Invalid storage input: {0}")]
    Invalid(&'static str),
    #[error("Plugin storage limit exceeded: {0}")]
    Limit(&'static str),
    #[error("Storage ownership check failed")]
    Ownership,
    #[error("Incompatible migration history at version {0}")]
    History(u32),
    #[error("Migration {version} failed: {reason}")]
    Migration { version: u32, reason: String },
    #[error("SQLite error {code}: {message}")]
    Sql { code: i32, message: String },
    #[error("Storage I/O error: {0}")]
    Io(String),
    #[error("The transfer has conflicts or a different record count")]
    Conflict,
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.kind().to_string())
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::Error as Sql;
        let (error, message) = match error {
            Sql::SqliteFailure(code, message) => {
                (code, message.unwrap_or_else(|| code.to_string()))
            }
            Sql::SqlInputError { error, msg, .. } => (error, msg),
            Sql::QueryReturnedNoRows => return Self::NotFound,
            Sql::InvalidParameterCount(..) => return Self::Invalid("parameter count"),
            _ => return Self::Invalid("invalid SQLite value, query or result"),
        };
        match error.code {
            ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked => Self::Busy,
            ErrorCode::OperationInterrupted => Self::Limit("query time or instruction count"),
            ErrorCode::DiskFull | ErrorCode::TooBig => Self::Limit("disk, row, SQL or value size"),
            ErrorCode::OutOfMemory => Self::Limit("SQLite memory or program size"),
            ErrorCode::CannotOpen | ErrorCode::SystemIoFailure => Self::Io(error.to_string()),
            _ => Self::Sql {
                code: error.extended_code,
                message: message.chars().take(512).collect(),
            },
        }
    }
}
