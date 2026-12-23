//! A small Markdown to Pango markup converter for briefs, plans and rule files, plus the helpers the
//! diff view needs. It covers what agents actually write: headings, bullets, numbered lists, fenced
//! code, `code` spans and **bold**. Everything else is shown as plain text. Output is always valid
//! Pango markup: user text is escaped first.

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

/// Escapes, then applies inline `code` and **bold**.
fn inline(text: &str) -> String {
    let escaped = escape(text);
    let mut out = String::new();
    let mut rest = escaped.as_str();
    while !rest.is_empty() {
        if let Some(stripped) = rest.strip_prefix("**") {
            if let Some(end) = stripped.find("**") {
                out.push_str(&format!("<b>{}</b>", &stripped[..end]));
                rest = &stripped[end + 2..];
                continue;
            }
        }
        if let Some(stripped) = rest.strip_prefix('`') {
            if let Some(end) = stripped.find('`') {
                out.push_str(&format!("<tt>{}</tt>", &stripped[..end]));
                rest = &stripped[end + 1..];
                continue;
            }
        }
        if let Some((replacement, consumed)) = link_or_image(rest) {
            out.push_str(&replacement);
            rest = &rest[consumed..];
            continue;
        }
        let mut chars = rest.chars();
        if let Some(c) = chars.next() {
            out.push(c);
        }
        rest = chars.as_str();
    }
    out
}

/// `[text](https://...)` becomes a link, shown as text until it is clicked. Only http and https are
/// linked. Images are never fetched: `![alt](url)` shows as `[image: alt]`. Works on escaped text.
fn link_or_image(rest: &str) -> Option<(String, usize)> {
    let (is_image, body) = match rest.strip_prefix("![") {
        Some(b) => (true, b),
        None => (false, rest.strip_prefix('[')?),
    };
    let close = body.find("](")?;
    let text = &body[..close];
    let after = &body[close + 2..];
    let end = after.find(')')?;
    let url = &after[..end];
    let consumed = rest.len() - after.len() + end + 1;
    if text.contains('[') || text.contains('\n') {
        return None;
    }
    if is_image {
        return Some((format!("[image: {text}]"), consumed));
    }
    let linkable = (url.starts_with("https://") || url.starts_with("http://"))
        && !url.contains(['"', '\'', ' ', '<', '>']);
    Some((
        if linkable {
            format!("<a href=\"{url}\">{text}</a>")
        } else {
            format!("{text} ({url})")
        },
        consumed,
    ))
}

pub fn to_pango(markdown: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_code = false;
    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            out.push(format!("<tt>{}</tt>", escape(line)));
            continue;
        }
        let trimmed = line.trim_start();
        let indent = &line[..line.len() - trimmed.len()];
        if let Some(h) = trimmed.strip_prefix("### ") {
            out.push(format!("<b>{}</b>", inline(h)));
        } else if let Some(h) = trimmed.strip_prefix("## ") {
            out.push(format!(
                "<span size=\"large\" weight=\"bold\">{}</span>",
                inline(h)
            ));
        } else if let Some(h) = trimmed.strip_prefix("# ") {
            out.push(format!(
                "<span size=\"x-large\" weight=\"bold\">{}</span>",
                inline(h)
            ));
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            out.push(format!("{indent}\u{2022} {}", inline(item)));
        } else {
            out.push(format!("{indent}{}", inline(trimmed)));
        }
    }
    out.join("\n")
}

mod blocks;
pub use blocks::{
    blocks, is_rtl, opens_from_text, preview, Align, Block, Callout, Item, Kind, Marker,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLine {
    Added,
    Removed,
    Hunk,
    Header,
    Context,
}

/// A commit id is shown short; a branch name is left as it is.
pub fn short_base(base: &str) -> String {
    if base.len() >= 12 && base.chars().all(|c| c.is_ascii_hexdigit()) {
        base[..8].to_string()
    } else {
        base.to_string()
    }
}

pub fn classify_diff_line(line: &str) -> DiffLine {
    if line.starts_with("+++")
        || line.starts_with("---")
        || line.starts_with("diff ")
        || line.starts_with("index ")
    {
        DiffLine::Header
    } else if line.starts_with("@@") {
        DiffLine::Hunk
    } else if line.starts_with('+') {
        DiffLine::Added
    } else if line.starts_with('-') {
        DiffLine::Removed
    } else {
        DiffLine::Context
    }
}

/// "3 files changed, +12 -4" from a unified diff.
pub fn diff_summary(patch: &str) -> String {
    let files = patch
        .lines()
        .filter(|l| l.starts_with("diff --git "))
        .count();
    let mut added = 0;
    let mut removed = 0;
    for line in patch.lines() {
        match classify_diff_line(line) {
            DiffLine::Added => added += 1,
            DiffLine::Removed => removed += 1,
            _ => {}
        }
    }
    format!(
        "{files} file{} changed, +{added} -{removed}",
        if files == 1 { "" } else { "s" }
    )
}

/// `<graduate root>/<slug of name>`, the default destination for "Graduate to repo".
pub fn graduate_destination(root: &str, name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    let slug = if slug.is_empty() { "new-repo" } else { slug };
    format!("{}/{slug}", root.trim_end_matches('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_text_is_escaped_so_markup_stays_valid() {
        assert_eq!(to_pango("a <b> & c"), "a &lt;b&gt; &amp; c");
        assert_eq!(to_pango("**<x>**"), "<b>&lt;x&gt;</b>");
    }

    #[test]
    fn headings_bullets_bold_and_code_spans() {
        let out = to_pango("# Title\n- one **two**\n1. `x`");
        assert!(out.starts_with("<span size=\"x-large\" weight=\"bold\">Title</span>"));
        assert!(out.contains("\u{2022} one <b>two</b>"));
        assert!(out.contains("1. <tt>x</tt>"));
    }

    #[test]
    fn fenced_code_is_monospace_and_not_interpreted() {
        let out = to_pango("```\n# not a heading **x**\n```");
        assert_eq!(out, "<tt># not a heading **x**</tt>");
    }

    #[test]
    fn a_commit_base_is_shortened_and_a_branch_is_not() {
        assert_eq!(
            short_base("4b825dc642cb6eb9a060e54bf8d69288fbee4904"),
            "4b825dc6"
        );
        assert_eq!(short_base("main"), "main");
        assert_eq!(short_base("deadbeef"), "deadbeef");
    }

    #[test]
    fn links_are_http_only_and_images_are_never_loaded() {
        assert_eq!(
            to_pango("[docs](https://example.test/a?b=1&c=2)"),
            "<a href=\"https://example.test/a?b=1&amp;c=2\">docs</a>"
        );
        assert!(!to_pango("[x](javascript:alert(1))").contains("<a "));
        assert_eq!(
            to_pango("![logo](https://tracker.test/p.png)"),
            "[image: logo]"
        );
        assert!(
            !to_pango("<img src=\"https://tracker.test/p.png\"> <script>x</script>")
                .contains("<img")
        );
        assert!(!to_pango("[a](https://x.test/\"onclick=\"y)").contains("<a "));
    }

    #[test]
    fn unbalanced_markers_are_left_alone() {
        assert_eq!(to_pango("a ** b ` c"), "a ** b ` c");
    }

    #[test]
    fn diff_lines_are_classified() {
        assert_eq!(classify_diff_line("+++ b/x"), DiffLine::Header);
        assert_eq!(classify_diff_line("+let a = 1;"), DiffLine::Added);
        assert_eq!(classify_diff_line("-let a = 0;"), DiffLine::Removed);
        assert_eq!(classify_diff_line("@@ -1 +1 @@"), DiffLine::Hunk);
        assert_eq!(classify_diff_line(" unchanged"), DiffLine::Context);
    }

    #[test]
    fn diff_summary_counts_files_and_lines() {
        let patch = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n-old\n+new\n+newer\n";
        assert_eq!(diff_summary(patch), "1 file changed, +2 -1");
        assert_eq!(diff_summary(""), "0 files changed, +0 -0");
    }

    #[test]
    fn graduate_destination_slugs_the_name() {
        assert_eq!(
            graduate_destination("/home/u/code/", "My Cool Idea!"),
            "/home/u/code/my-cool-idea"
        );
        assert_eq!(graduate_destination("/r", "???"), "/r/new-repo");
    }
}
