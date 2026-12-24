//! The `Source` trait and the shared token type.

use crate::error::IntakeError;
use async_trait::async_trait;
use std::fmt;
use switchyard_proto::model::{Person, SourceItem, SourceKind};

#[async_trait]
pub trait Source: Send + Sync {
    fn kind(&self) -> SourceKind;
    /// Fetches the current items, following pagination.
    async fn poll(&self) -> Result<Vec<SourceItem>, IntakeError>;
    /// Reads the item whole: the same item, up to date, with its `detail`. A source that has
    /// nothing more than what its poll fetched answers the item as it is.
    async fn detail(&self, item: &SourceItem) -> Result<SourceItem, IntakeError> {
        Ok(item.clone())
    }
    /// Does one of the actions that `detail` lists, once: a write that may have arrived is never
    /// sent again. `value` is empty for an action that takes none.
    async fn act(&self, item: &SourceItem, action: &str, value: &str) -> Result<(), IntakeError> {
        let _ = (item, value);
        Err(IntakeError::Invalid(format!("no such action: {action}")))
    }
    /// The people this item can be assigned to whose name matches `query`.
    async fn people(&self, item: &SourceItem, query: &str) -> Result<Vec<Person>, IntakeError> {
        let _ = (item, query);
        Ok(Vec::new())
    }
    /// Posts a comment on the item as the token's owner.
    async fn comment(&self, item: &SourceItem, body: &str) -> Result<(), IntakeError>;
}

/// An API token that never prints itself.
#[derive(Clone)]
pub struct Token(String);

impl Token {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

pub(crate) fn ensure_kind(item: &SourceItem, expected: SourceKind) -> Result<(), IntakeError> {
    if item.source == expected {
        Ok(())
    } else {
        Err(IntakeError::Invalid(format!(
            "item {} is not a {:?} item",
            item.id, expected
        )))
    }
}

/// "9 May 2024" of a date or a timestamp; empty when there is none.
pub(crate) fn day(value: &serde_json::Value) -> String {
    let date = value.as_str().and_then(|text| text.get(..10));
    date.and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .map(|d| d.format("%-d %b %Y").to_string())
        .unwrap_or_default()
}

pub(crate) fn truncate_title(text: &str, max_chars: usize) -> String {
    let first_line = text.lines().next().unwrap_or("").trim();
    if first_line.chars().count() <= max_chars {
        first_line.to_string()
    } else {
        let cut: String = first_line.chars().take(max_chars).collect();
        format!("{cut}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_debug_is_redacted() {
        assert!(!format!("{:?}", Token::new("abc123")).contains("abc123"));
    }
}
