//! Validation of anything that reaches argv or a path, and removal of secrets from messages.

use crate::ExtensionsError;

const MAX_NAME: usize = 100;
const MAX_SOURCE: usize = 500;

/// Plugin, marketplace and skill-folder names: one path segment, never starting with '-' or '.'.
pub fn validate_name(what: &str, name: &str) -> Result<(), ExtensionsError> {
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
    let rest_ok = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if name.len() > MAX_NAME || !first_ok || !rest_ok || name.contains("..") {
        return Err(ExtensionsError::Invalid(format!(
            "{what} must be 1-{MAX_NAME} letters, digits, '-', '_' or '.', starting with a letter or digit"
        )));
    }
    Ok(())
}

pub fn is_valid_name(name: &str) -> bool {
    validate_name("name", name).is_ok()
}

/// A marketplace source: `owner/repo[@ref]`, an https/ssh git URL, `git@host:path` or an absolute path.
pub fn validate_marketplace_source(source: &str) -> Result<(), ExtensionsError> {
    let bad = |why: &str| {
        Err(ExtensionsError::Invalid(format!(
            "marketplace source {why}"
        )))
    };
    if source.is_empty() || source.len() > MAX_SOURCE {
        return bad("must be 1-500 characters");
    }
    if source.starts_with('-') {
        return bad("must not start with '-'");
    }
    if source.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return bad("must not contain whitespace or control characters");
    }
    let is_url = source.starts_with("https://") || source.starts_with("ssh://");
    let is_scp = source.starts_with("git@") && source.contains(':');
    if is_url || is_scp {
        return Ok(());
    }
    if source.starts_with('/') {
        return if source.split('/').any(|part| part == "..") {
            bad("must not contain '..'")
        } else {
            Ok(())
        };
    }
    let repo = source.split('@').next().unwrap_or("");
    let parts: Vec<&str> = repo.split('/').collect();
    let repo_ok = parts.len() == 2
        && parts
            .iter()
            .all(|p| !p.is_empty() && !p.starts_with('.') && is_valid_name(p));
    if repo_ok && source.matches('@').count() <= 1 {
        return Ok(());
    }
    bad("must be owner/repo, an https or ssh git URL, or an absolute path")
}

const TOKEN_PREFIXES: [&str; 8] = [
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xox",
];

/// Removes credentials from CLI output before it reaches an error or a client:
/// URL userinfo and query strings, and common token shapes.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
        let (word, tail) = rest.split_at(end);
        out.push_str(&redact_word(word));
        let ws_end = tail
            .find(|c: char| !c.is_whitespace())
            .unwrap_or(tail.len());
        out.push_str(&tail[..ws_end]);
        rest = &tail[ws_end..];
    }
    out
}

fn redact_word(word: &str) -> String {
    if TOKEN_PREFIXES
        .iter()
        .any(|p| word.find(p).is_some_and(|i| word.len() - i >= p.len() + 8))
    {
        return "***".into();
    }
    let Some(scheme_end) = word.find("://") else {
        return word.to_string();
    };
    let (scheme, after) = word.split_at(scheme_end + 3);
    let authority_end = after.find('/').unwrap_or(after.len());
    let (authority, path) = after.split_at(authority_end);
    let authority = match authority.rfind('@') {
        Some(at) => format!("***@{}", &authority[at + 1..]),
        None => authority.to_string(),
    };
    let path = path.split(['?', '#']).next().unwrap_or("");
    let had_query = after.contains('?') || after.contains('#');
    let trailing: String = if had_query {
        // Keep trailing punctuation such as ';' or '.' that followed the query.
        word.chars()
            .rev()
            .take_while(|c| matches!(c, ';' | ',' | '.' | ')' | '\'' | '"'))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    } else {
        String::new()
    };
    format!("{scheme}{authority}{path}{trailing}")
}
