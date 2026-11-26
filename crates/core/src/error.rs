use serde::Serialize;
use serde_json::Value;
use std::io;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Serialize, thiserror::Error)]
#[error("{message}")]
pub struct Error {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub details: Value,
}

impl Error {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: Value::Null,
        }
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = details;
        self
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        let code = match error.kind() {
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                "PERMISSION_DENIED"
            }
            io::ErrorKind::StorageFull => "STORAGE_FULL",
            io::ErrorKind::WouldBlock => "WORKSPACE_LOCKED",
            _ => "IO_ERROR",
        };
        Self::new(code, error.to_string())
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode;

        let code = match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => "WORKSPACE_LOCKED",
            Some(ErrorCode::ReadOnly | ErrorCode::PermissionDenied) => "PERMISSION_DENIED",
            Some(ErrorCode::DiskFull) => "STORAGE_FULL",
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => "WORKSPACE_CORRUPT",
            Some(ErrorCode::ConstraintViolation) => "INVARIANT_VIOLATION",
            _ => "DATABASE_ERROR",
        };
        Self::new(code, error.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::new("INVALID_JSON", error.to_string())
    }
}
