//! Markdown for text that comes from a source.

/// Escapes what would read as Markdown inside a line. Addresses stay whole, and so do
/// underscores inside a word, which mean nothing there.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("https://") || rest.starts_with("http://") {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        if c == '_' {
            let run = rest.len() - rest.trim_start_matches('_').len();
            let within_word = out.ends_with(char::is_alphanumeric)
                && rest[run..].starts_with(char::is_alphanumeric);
            for _ in 0..run {
                out.push_str(if within_word { "_" } else { "\\_" });
            }
            rest = &rest[run..];
            continue;
        }
        if matches!(c, '\\' | '`' | '*' | '[' | ']' | '<' | '~') || (c == '&' && is_entity(rest)) {
            out.push('\\');
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn is_entity(text: &str) -> bool {
    let name = text[1..].trim_start_matches('#');
    let end = name.find(|c: char| !c.is_ascii_alphanumeric());
    end.is_some_and(|end| end > 0 && name[end..].starts_with(';'))
}

/// Escapes the signs that would make a line a heading, a quote, a list or a rule.
pub fn escape_line_starts(text: &str) -> String {
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| {
            let line = line.trim_start();
            if line.starts_with(['#', '>', '+', '-', '=', '|']) {
                return format!("\\{line}");
            }
            let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let after = &line[digits..];
            let numbered = digits > 0
                && after.starts_with(['.', ')'])
                && (after.len() == 1 || after[1..].starts_with(' '));
            if numbered {
                format!("{}\\{after}", &line[..digits])
            } else {
                line.to_string()
            }
        })
        .collect();
    lines.join("\n")
}

/// A fence of backticks that the code cannot close.
fn fence(code: &str, at_least: usize) -> String {
    let longest = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat((longest + 1).max(at_least))
}

pub fn code_span(code: &str) -> String {
    let fence = fence(code, 1);
    let pad = if code.starts_with('`') || code.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{code}{pad}{fence}")
}

pub fn code_block(code: &str, language: &str) -> String {
    let fence = fence(code, 3);
    let language: String = language
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '+' | '#' | '_' | '.'))
        .collect();
    let code = code.trim_end_matches('\n');
    format!("{fence}{language}\n{code}\n{fence}")
}

pub fn quote(text: &str) -> String {
    let lines: Vec<String> = text
        .trim_end()
        .split('\n')
        .map(|line| match line {
            "" => ">".into(),
            line => format!("> {line}"),
        })
        .collect();
    lines.join("\n")
}

/// `label` is Markdown already.
pub fn link(label: &str, url: &str) -> String {
    let url = url
        .replace('(', "%28")
        .replace(')', "%29")
        .replace(' ', "%20");
    format!("[{label}]({url})")
}

/// Markdown that GitHub users wrote, without its HTML. Code is left as it is.
pub fn from_html(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut html = Html::default();
    let mut rest = text.as_str();
    while !rest.is_empty() {
        let read = text.len() - rest.len();
        if read == 0 || text[..read].ends_with('\n') {
            let after_blank = read == 0 || text[..read].ends_with("\n\n");
            rest = html.line_start(rest, after_blank);
        }
        rest = html.next(rest);
    }
    html.out.trim_start_matches('\n').trim_end().to_string()
}

#[derive(Default)]
struct Html {
    out: String,
    /// One per open list: the next number of a numbered one.
    lists: Vec<Option<u64>>,
    /// One per open `<a>`: its address.
    links: Vec<Option<String>>,
}

impl Html {
    fn trim_line(&mut self) {
        let end = self.out.trim_end_matches([' ', '\t']).len();
        self.out.truncate(end);
    }

    fn line_break(&mut self) {
        self.trim_line();
        if !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push('\n');
        }
    }

    fn block_break(&mut self) {
        self.line_break();
        if !self.out.is_empty() && !self.out.ends_with("\n\n") {
            self.out.push('\n');
        }
    }

    /// Takes fenced and indented code whole, and drops the indentation in front of a tag.
    fn line_start<'a>(&mut self, rest: &'a str, after_blank: bool) -> &'a str {
        let line = rest.split_inclusive('\n').next().unwrap_or(rest);
        let body = line.trim_start_matches([' ', '\t']);
        if let Some(fence) = opening_fence(body) {
            let mut end = line.len();
            for next in rest[end..].split_inclusive('\n') {
                end += next.len();
                let next = next.trim();
                if next.starts_with(fence) && next.trim_start_matches(&fence[..1]).is_empty() {
                    break;
                }
            }
            self.out.push_str(&rest[..end]);
            return &rest[end..];
        }
        let indented = line.starts_with("    ") || line.starts_with('\t');
        if indented && after_blank && self.lists.is_empty() {
            let mut end = 0;
            for next in rest.split_inclusive('\n') {
                if !(next.starts_with("    ") || next.starts_with('\t') || next.trim().is_empty()) {
                    break;
                }
                end += next.len();
            }
            self.out.push_str(&rest[..end]);
            return &rest[end..];
        }
        if body.starts_with('<') {
            return &rest[line.len() - body.len()..];
        }
        rest
    }

    fn next<'a>(&mut self, rest: &'a str) -> &'a str {
        let Some(c) = rest.chars().next() else {
            return rest;
        };
        match c {
            '\n' => {
                if !self.out.is_empty()
                    && !self.out.ends_with("\n\n")
                    && !self.out.ends_with("  \n")
                {
                    self.out.push('\n');
                }
            }
            '`' => {
                let run = rest.len() - rest.trim_start_matches('`').len();
                let end = closing_run(&rest[run..], run).map_or(run, |at| run + at + run);
                self.out.push_str(&rest[..end]);
                return &rest[end..];
            }
            '!' if rest.starts_with("![](") => {
                self.out.push_str("[picture](");
                return &rest[4..];
            }
            '!' if rest.starts_with("![") => {
                self.out.push('[');
                return &rest[2..];
            }
            '<' => {
                if let Some(comment) = rest.strip_prefix("<!--") {
                    return comment.find("-->").map_or("", |at| &comment[at + 3..]);
                }
                if let Some((tag, after)) = Tag::read(rest) {
                    return self.tag(&tag, after);
                }
                self.out.push('<');
            }
            c => self.out.push(c),
        }
        &rest[c.len_utf8()..]
    }

    fn tag<'a>(&mut self, tag: &Tag, after: &'a str) -> &'a str {
        match tag.name.as_str() {
            "br" => {
                self.trim_line();
                self.out.push_str("  \n");
            }
            "b" | "strong" => self.out.push_str("**"),
            "i" | "em" => self.out.push('_'),
            "s" | "strike" | "del" => self.out.push_str("~~"),
            "a" if tag.closing => {
                if let Some(Some(url)) = self.links.pop() {
                    self.out.push_str("](");
                    self.out
                        .push_str(&url.replace(' ', "%20").replace(')', "%29"));
                    self.out.push(')');
                }
            }
            "a" => {
                let url = tag.attribute("href").filter(|u| !u.is_empty());
                if url.is_some() {
                    self.out.push('[');
                }
                self.links.push(url);
            }
            "img" => {
                let name = tag.attribute("alt").filter(|a| !a.is_empty());
                let name = escape(&name.unwrap_or_else(|| "picture".into()));
                match tag.attribute("src") {
                    Some(url) => self.out.push_str(&link(&name, &url)),
                    None => self.out.push_str(&name),
                }
            }
            "code" | "pre" if !tag.closing => {
                let close = format!("</{}>", tag.name);
                // ASCII lowering keeps every byte in its place.
                let end = after
                    .to_ascii_lowercase()
                    .find(&close)
                    .unwrap_or(after.len());
                let code = plain(&after[..end]);
                if tag.name == "pre" {
                    self.block_break();
                    self.out.push_str(&code_block(code.trim_matches('\n'), ""));
                    self.block_break();
                } else {
                    self.out.push_str(&code_span(&code));
                }
                return &after[(end + close.len()).min(after.len())..];
            }
            "ul" | "ol" => {
                if tag.closing {
                    self.lists.pop();
                }
                if self.lists.is_empty() {
                    self.block_break();
                } else {
                    self.line_break();
                }
                if !tag.closing {
                    self.lists.push((tag.name == "ol").then_some(1));
                }
            }
            "li" if !tag.closing => {
                self.line_break();
                let width = |list: &Option<u64>| if list.is_some() { 3 } else { 2 };
                let parents = self.lists.len().saturating_sub(1);
                let indent: usize = self.lists.iter().take(parents).map(width).sum();
                self.out.push_str(&" ".repeat(indent));
                match self.lists.last_mut() {
                    Some(Some(number)) => {
                        self.out.push_str(&format!("{number}. "));
                        *number += 1;
                    }
                    _ => self.out.push_str("- "),
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.block_break();
                if !tag.closing {
                    let level = tag.name[1..].parse().unwrap_or(1);
                    self.out.push_str(&"#".repeat(level));
                    self.out.push(' ');
                }
            }
            "summary" => {
                if tag.closing {
                    self.out.push_str("**");
                    self.block_break();
                } else {
                    self.block_break();
                    self.out.push_str("**");
                }
            }
            "hr" => {
                self.block_break();
                self.out.push_str("---");
                self.block_break();
            }
            "p" | "div" | "details" | "blockquote" | "table" => self.block_break(),
            "tr" => self.line_break(),
            "td" | "th" if !tag.closing && !self.out.ends_with('\n') => self.out.push(' '),
            _ => {}
        }
        after
    }
}

fn opening_fence(line: &str) -> Option<&str> {
    let sign = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let run = line.len() - line.trim_start_matches(sign).len();
    // Backticks with more backticks behind them are a span inside a line.
    let span = sign == '`' && line[run..].contains('`');
    (run >= 3 && !span).then(|| &line[..run])
}

/// Where a run of exactly `length` backticks starts, within the same paragraph.
fn closing_run(text: &str, length: usize) -> Option<usize> {
    let paragraph = &text[..text.find("\n\n").unwrap_or(text.len())];
    let mut at = 0;
    while let Some(found) = paragraph[at..].find('`') {
        let start = at + found;
        let run = paragraph.len() - start - paragraph[start..].trim_start_matches('`').len();
        if run == length {
            return Some(start);
        }
        at = start + run;
    }
    None
}

/// The text of an HTML fragment: no tags, entities decoded.
fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(c) = rest.chars().next() {
        if let Some((_, after)) = Tag::read(rest) {
            rest = after;
            continue;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

struct Tag {
    name: String,
    closing: bool,
    attributes: String,
}

impl Tag {
    /// A tag at the start of `text`, and what follows it. An address in angle brackets is none.
    fn read(text: &str) -> Option<(Tag, &str)> {
        let inner = text.strip_prefix('<')?;
        let closing = inner.starts_with('/');
        let inner = inner.strip_prefix('/').unwrap_or(inner);
        if !inner.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return None;
        }
        let name_end = inner.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))?;
        if !inner[name_end..].starts_with(|c: char| c.is_whitespace() || c == '/' || c == '>') {
            return None;
        }
        let mut quoted = None;
        for (at, c) in inner[name_end..].char_indices() {
            match (quoted, c) {
                (None, '"' | '\'') => quoted = Some(c),
                (None, '>') => {
                    let tag = Tag {
                        name: inner[..name_end].to_ascii_lowercase(),
                        closing,
                        attributes: inner[name_end..name_end + at].to_string(),
                    };
                    return Some((tag, &inner[name_end + at + 1..]));
                }
                (None, '<') => return None,
                (Some(open), c) if c == open => quoted = None,
                _ => {}
            }
        }
        None
    }

    fn attribute(&self, wanted: &str) -> Option<String> {
        let mut rest = self.attributes.as_str();
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
            if rest.is_empty() {
                return None;
            }
            let end = rest
                .find(|c: char| c.is_whitespace() || c == '=')
                .unwrap_or(rest.len());
            let name = &rest[..end];
            rest = rest[end..].trim_start();
            let mut value = "";
            if let Some(after) = rest.strip_prefix('=') {
                let after = after.trim_start();
                (value, rest) = match after.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                    Some(quote) => after[1..].split_once(quote).unwrap_or((&after[1..], "")),
                    None => after.split_at(after.find(char::is_whitespace).unwrap_or(after.len())),
                };
            }
            if name.eq_ignore_ascii_case(wanted) {
                return Some(value.replace("&amp;", "&"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_comments_and_inline_tags_become_markdown() {
        let text = "<!-- template: delete me\n-->\n## What\r\n<b>bold</b> <i>it</i> <code>a&lt;b</code><br>next \
            <a href=\"https://example.test/x\">link</a>\n\n<details>\n  <summary>Logs &amp; more</summary>\n\n  \
            <span>inside</span>\n</details>\n<img alt=\"chart\" src=\"https://example.test/c.png\"> \
            ![](https://example.test/d.png) <sub>small</sub>";
        assert_eq!(
            from_html(text),
            "## What\n**bold** _it_ `a<b`  \nnext [link](https://example.test/x)\n\n\
             **Logs &amp; more**\n\ninside\n\n[chart](https://example.test/c.png) \
             [picture](https://example.test/d.png) small"
        );
    }

    #[test]
    fn lists_headings_and_preformatted_text() {
        let text = "<h3>Title</h3>\n<ul>\n  <li>one</li>\n  <li>two\n  <ol><li>deep</li></ol></li>\n</ul>\n\
            <p>after</p><pre><code>if a &lt; b {}\n</code></pre>";
        assert_eq!(
            from_html(text),
            "### Title\n\n- one\n- two\n  1. deep\n\nafter\n\n```\nif a < b {}\n```"
        );
    }

    #[test]
    fn code_and_things_that_are_no_tags_stay() {
        let text = "Use `Vec<String>` and <https://example.test> or a < b.\n\n```html\n<b>x</b>\n<!-- y -->\n\n\n\nz\n```\n\n    <i>indented</i>\n\ndone";
        assert_eq!(from_html(text), text);
    }
}
