//! The `Source` trait and the shared token type.

use crate::error::IntakeError;
use async_trait::async_trait;
use std::fmt;
use switchyard_proto::model::{SourceItem, SourceKind};

#[async_trait]
pub trait Source: Send + Sync {
    fn kind(&self) -> SourceKind;
    /// Fetches the current items, following pagination.
    async fn poll(&self) -> Result<Vec<SourceItem>, IntakeError>;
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
