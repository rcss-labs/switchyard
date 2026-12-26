//! The rules of a database that need the list or the engine. Stubs until they are built.

use super::super::*;
use super::book::{Row, Stored};
use std::collections::BTreeMap;
use switchyard_proto::{is_database, CaPrint, ServerInput};

/// The rules of `servers.save` that need the list.
///
/// Until it is built, no database is saved: its fields would be dropped.
pub(super) fn save_problem(
    input: &ServerInput,
    _rows: &[Row],
    _old: Option<&Stored>,
) -> Option<RpcError> {
    is_database(&input.protocol).then(|| conflict("Databases are not built yet."))
}

/// The certificates of a CA file in base64, and their print.
#[allow(dead_code)]
pub(super) fn ca_of(_text: &str, _name: Option<&str>) -> Result<(Vec<String>, CaPrint), RpcError> {
    Err(conflict("Databases are not built yet."))
}

/// For each database protocol, how to make a login that can only read.
#[allow(dead_code)]
pub(crate) fn howto() -> BTreeMap<String, String> {
    BTreeMap::new()
}
