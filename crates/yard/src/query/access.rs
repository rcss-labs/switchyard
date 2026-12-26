//! The check of the login: whether it can write.

use chrono::{DateTime, Utc};
use switchyard_proto::{Access, AccessReport};

/// One statement for [`super::postgres::fixed`]: rows of `(kind, name)`.
pub const POSTGRES_CHECK: &str = "";

/// The actions of MongoDB that are reading.
pub const MONGO_READING: &[&str] = &[];

/// Refuses: a check that is not built passes no login.
fn not_built() -> AccessReport {
    AccessReport {
        reads_only: false,
        findings: vec!["The check of the login is not built yet.".into()],
    }
}

/// The findings of the rows of [`POSTGRES_CHECK`].
pub fn of_postgres(_rows: &[Vec<Option<String>>]) -> AccessReport {
    not_built()
}

/// The findings of the answer of [`super::mongo::privileges`].
pub fn of_mongo(_status: &bson::Document) -> AccessReport {
    not_built()
}

/// Whether the login is to be checked again.
pub fn due(_access: Option<&Access>, _now: DateTime<Utc>) -> bool {
    true
}
