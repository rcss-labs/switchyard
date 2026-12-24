//! Texts that come from agents and tools: plain, one line.

/// One line, without control characters.
pub(super) fn plain(text: &str) -> String {
    let parts: Vec<&str> = text
        .split(|c: char| c.is_control())
        .filter(|p| !p.is_empty())
        .collect();
    parts.join(" ").trim().to_string()
}

/// The same, cut to `most` characters with "…".
pub(super) fn cut(text: &str, most: usize) -> String {
    let plain = plain(text);
    if plain.chars().count() <= most {
        return plain;
    }
    let mut cut: String = plain.chars().take(most.saturating_sub(1)).collect();
    cut.push('…');
    cut
}
