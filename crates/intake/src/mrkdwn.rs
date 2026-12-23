//! Slack's `mrkdwn` to Markdown (for what is shown) and to plain text (for titles).
//! <https://docs.slack.dev/messaging/formatting-message-text>

use crate::markdown::link;
use std::collections::HashSet;

/// The name of a user id, when it is known.
pub type Names<'a> = dyn Fn(&str) -> Option<String> + 'a;

/// The ids of the users a text mentions.
pub fn user_ids(text: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for token in text.split('<').skip(1) {
        let Some((inside, _)) = token.split_once('>') else {
            continue;
        };
        if let Some(rest) = inside.strip_prefix('@') {
            let id = rest.split('|').next().unwrap_or(rest);
            if !id.is_empty() && !ids.iter().any(|known| known == id) {
                ids.push(id.to_string());
            }
        }
    }
    ids
}

pub fn to_markdown(text: &str, names: &Names) -> String {
    Render {
        names,
        plain: false,
    }
    .text(text)
}

/// Without any Markdown signs, for a title.
pub fn to_plain(text: &str, names: &Names) -> String {
    Render { names, plain: true }.text(text)
}

/// Text that is not meant as Markdown, so that none of it is read as such.
pub fn escape(text: &str) -> String {
    text.lines()
        .map(|line| guard_start(&escape_inline(line)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a model wrote, as Markdown: bold, code, lists and links to `known` addresses stay, and
/// everything else is text. Other addresses are replaced with `instead`.
pub fn from_model(text: &str, known: &HashSet<String>, instead: &str) -> String {
    let lines: Vec<String> = text
        .lines()
        .map(|line| known_links_only(line.trim_end(), known, instead))
        .collect();
    let mut out: Vec<String> = Vec::new();
    let mut in_list = false;
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at].trim_start();
        if let Some(end) = fence_end(&lines, at) {
            let language: String = line[3..]
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .collect();
            out.push(format!("```{language}"));
            out.extend_from_slice(&lines[at + 1..end]);
            out.push("```".into());
            at = end + 1;
            in_list = false;
            continue;
        }
        match list_item(line) {
            Some((marker, rest)) => {
                // Further in only below another item: on its own it would be a block of code.
                let indent = lines[at].len() - line.len();
                let indent = if in_list { indent.min(8) } else { 0 };
                let text = guard_start(&inline_from_model(rest, false));
                out.push(format!("{}{marker} {text}", " ".repeat(indent)));
                in_list = true;
            }
            None => {
                out.push(guard_start(&inline_from_model(line, false)));
                in_list = false;
            }
        }
        at += 1;
    }
    out.join("\n")
}

/// One line a model wrote, for a title or a list row: no Markdown signs at all.
pub fn plain_from_model(text: &str, known: &HashSet<String>, instead: &str) -> String {
    let mut line = text.trim_start_matches(['#', '>', ' ']);
    if let Some((_, rest)) = list_item(line) {
        line = rest;
    }
    // Links go first: the address of one is not shown, known or not.
    let plain = inline_from_model(line, true);
    known_links_only(&plain, known, instead)
}

/// The line that closes the fence opening at `at`.
fn fence_end(lines: &[String], at: usize) -> Option<usize> {
    lines[at]
        .trim_start()
        .strip_prefix("```")
        .filter(|rest| !rest.contains('`'))?;
    let closes = |line: &String| {
        let line = line.trim();
        line.starts_with("```") && line.chars().all(|c| c == '`')
    };
    (at + 1..lines.len()).find(|i| closes(&lines[*i]))
}

/// The marker and the text of a list item.
fn list_item(line: &str) -> Option<(&str, &str)> {
    for bullet in ["- ", "* ", "+ ", "• "] {
        if let Some(rest) = line.strip_prefix(bullet) {
            return Some(("-", rest.trim_start()));
        }
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = line[digits..].strip_prefix(". ")?;
    (1..=3)
        .contains(&digits)
        .then(|| (&line[..digits + 1], rest.trim_start()))
}

fn inline_from_model(text: &str, plain: bool) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut buffer = String::new();
    let flush = |buffer: &mut String, out: &mut String| {
        match plain {
            true => out.push_str(buffer),
            false => out.push_str(&escape_inline(buffer)),
        }
        buffer.clear();
    };
    let text_of = |from: usize, to: usize| chars[from..to].iter().collect::<String>();
    let mut i = 0;
    while i < chars.len() {
        let run = chars[i..].iter().take_while(|c| **c == chars[i]).count();
        if chars[i] == '`' {
            if let Some(end) = code_end(&chars, i + run, run) {
                flush(&mut buffer, &mut out);
                match plain {
                    true => out.push_str(&text_of(i + run, end)),
                    false => out.push_str(&text_of(i, end + run)),
                }
                i = end + run;
            } else {
                buffer.push_str(&text_of(i, i + run));
                i += run;
            }
            continue;
        }
        if chars[i] == '*' && run == 2 {
            if let Some(end) = bold_end(&chars, i + 2) {
                flush(&mut buffer, &mut out);
                let inner = inline_from_model(&text_of(i + 2, end), plain);
                let sign = if plain { "" } else { "**" };
                out.push_str(&format!("{sign}{inner}{sign}"));
                i = end + 2;
                continue;
            }
        }
        // A picture is not a link with a mark before it: it stays text.
        if chars[i] == '[' && (i == 0 || chars[i - 1] != '!') {
            if let Some((label, url, end)) = link_at(&chars, i) {
                flush(&mut buffer, &mut out);
                match plain {
                    true => out.push_str(&inline_from_model(&label, true)),
                    false => out.push_str(&link(&escape_inline(&label), &url)),
                }
                i = end;
                continue;
            }
        }
        // Single signs style a word; a title loses them, a text shows them.
        if plain && run == 1 && matches!(chars[i], '*' | '_' | '~') {
            if let Some(end) = closing(&chars, i) {
                flush(&mut buffer, &mut out);
                out.push_str(&inline_from_model(&text_of(i + 1, end), true));
                i = end + 1;
                continue;
            }
        }
        buffer.push_str(&text_of(i, i + run));
        i += run;
    }
    flush(&mut buffer, &mut out);
    out
}

/// Where a run of exactly `length` backticks starts again, from `from` on.
fn code_end(chars: &[char], from: usize, length: usize) -> Option<usize> {
    let mut i = from;
    while i < chars.len() {
        let run = chars[i..].iter().take_while(|c| **c == '`').count();
        if run == length {
            return Some(i);
        }
        i += run.max(1);
    }
    None
}

/// Where the `**` that closes bold text starting at `from` stands. Code is passed over.
fn bold_end(chars: &[char], from: usize) -> Option<usize> {
    let word = |i: usize| {
        chars
            .get(i)
            .is_some_and(|c| !c.is_whitespace() && *c != '*')
    };
    if !word(from) {
        return None;
    }
    let mut i = from;
    while i < chars.len() {
        let run = chars[i..].iter().take_while(|c| **c == chars[i]).count();
        if chars[i] == '`' {
            i = code_end(chars, i + run, run).map_or(i + run, |end| end + run);
            continue;
        }
        if chars[i] == '*' && run == 2 && i > from && word(i - 1) {
            return Some(i);
        }
        i += run;
    }
    None
}

/// `[label](address)` at `at`: the label, the address and where it ends.
fn link_at(chars: &[char], at: usize) -> Option<(String, String, usize)> {
    let close = at + chars[at..].iter().position(|c| *c == ']')?;
    let label: String = chars[at + 1..close].iter().collect();
    if label.contains('[') || chars.get(close + 1) != Some(&'(') {
        return None;
    }
    let rest: String = chars[close + 2..].iter().collect();
    let mut depth = 0;
    let (length, _) = rest.chars().enumerate().find(|(_, c)| {
        depth += i32::from(*c == '(') - i32::from(*c == ')');
        depth < 0
    })?;
    let url: String = rest.chars().take(length).collect();
    let web = url.starts_with("http://") || url.starts_with("https://");
    (web && !url.contains(char::is_whitespace)).then(|| (label, url, close + 2 + length + 1))
}

/// Puts `instead` where a text holds an address that is not one of `known`. An address goes on
/// until a space, however far a renderer might take it.
pub fn known_links_only(text: &str, known: &HashSet<String>, instead: &str) -> String {
    let mut out = String::new();
    let mut copied = 0;
    for (start, url) in addresses(text, "<>\"`") {
        if !known.contains(url) {
            out.push_str(&text[copied..start]);
            out.push_str(instead);
            copied = start + url.len();
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// The addresses in a Slack or Markdown text, in order, each once: everything an app could make
/// a link of.
pub fn urls(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for (_, url) in addresses(text, "<>|\"'`[]{}") {
        if !found.iter().any(|known| known == url) {
            found.push(url.to_string());
        }
    }
    found
}

/// `scheme://`, `www.` and `mailto:` in any spelling, each up to a space or one of `ends`.
fn addresses<'a>(text: &'a str, ends: &str) -> Vec<(usize, &'a str)> {
    let lower = text.to_ascii_lowercase();
    let mut starts: Vec<usize> = lower
        .match_indices("://")
        .filter_map(|(at, _)| {
            let scheme = lower[..at]
                .bytes()
                .rev()
                .take_while(|b| b.is_ascii_alphanumeric() || b"+.-".contains(b))
                .count();
            (scheme > 0).then(|| at - scheme)
        })
        .collect();
    for sign in ["www.", "mailto:"] {
        starts.extend(lower.match_indices(sign).filter_map(|(at, _)| {
            let inside = text[..at]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
            (!inside).then_some(at)
        }));
    }
    starts.sort_unstable();
    let mut found = Vec::new();
    let mut taken = 0;
    for start in starts {
        if start < taken {
            continue;
        }
        let rest = &text[start..];
        let end = rest
            .find(|c: char| c.is_whitespace() || ends.contains(c))
            .unwrap_or(rest.len());
        found.push((start, trim_url(&rest[..end])));
        taken = start + end;
    }
    found
}

/// Punctuation that ends a sentence, not the address.
pub fn trim_url(mut url: &str) -> &str {
    loop {
        let unbalanced = [('(', ')'), ('[', ']'), ('{', '}')]
            .iter()
            .any(|(open, close)| {
                url.ends_with(*close) && url.matches(*close).count() > url.matches(*open).count()
            });
        if unbalanced || url.ends_with(['.', ',', ';', ':', '!', '?', '\\', '*', '~', '\'']) {
            url = &url[..url.len() - 1];
        } else {
            return url;
        }
    }
}

fn decode(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn escape_inline(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let starts = |i: usize, word: &str| {
        word.chars()
            .enumerate()
            .all(|(n, c)| chars.get(i + n) == Some(&c))
    };
    while i < chars.len() {
        let c = chars[i];
        // An address is left as it is: a backslash would become part of it.
        if c == 'h' && (starts(i, "http://") || starts(i, "https://")) {
            while i < chars.len() && !chars[i].is_whitespace() && !"<>\"'`[]".contains(chars[i]) {
                out.push(chars[i]);
                i += 1;
            }
            continue;
        }
        let next = chars.get(i + 1).copied();
        let in_a_word = i > 0 && chars[i - 1].is_alphanumeric();
        let sign = match c {
            '\\' | '`' | '*' | '[' | ']' | '<' | '~' => true,
            '_' => !(in_a_word && next.is_some_and(char::is_alphanumeric)),
            '&' => next.is_some_and(|n| n.is_alphanumeric() || n == '#'),
            _ => false,
        };
        if sign {
            out.push('\\');
        }
        out.push(c);
        i += 1;
    }
    out
}

/// A line that would be a heading or a quote, or make one of the line above.
fn guard_start(line: &str) -> String {
    let trimmed = line.trim_start();
    let underline = !trimmed.is_empty()
        && (trimmed.chars().all(|c| c == '=') || trimmed.chars().all(|c| c == '-'));
    if trimmed.starts_with(['#', '>']) || underline {
        let indent = &line[..line.len() - trimmed.len()];
        format!("{indent}\\{trimmed}")
    } else {
        line.to_string()
    }
}

struct Render<'a> {
    names: &'a Names<'a>,
    plain: bool,
}

impl Render<'_> {
    fn text(&self, text: &str) -> String {
        let parts: Vec<&str> = text.split("```").collect();
        let mut blocks = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            // A fence that is never closed is not one.
            let code = i % 2 == 1 && i + 1 < parts.len();
            let block = if code {
                let inside = decode(part.trim_matches('\n'));
                if self.plain {
                    inside
                } else {
                    format!("```\n{inside}\n```")
                }
            } else {
                self.lines(part.trim_matches('\n'))
            };
            if !block.is_empty() {
                blocks.push(block);
            }
        }
        blocks.join("\n")
    }

    fn lines(&self, text: &str) -> String {
        let mut out = String::new();
        let mut before: Option<(bool, bool)> = None; // (empty, quoted)
        for line in text.split('\n') {
            let quoted = line.strip_prefix("&gt;").or_else(|| line.strip_prefix('>'));
            let body = quoted.map_or(line, |q| q.strip_prefix(' ').unwrap_or(q));
            let trimmed = body.trim_start();
            let indent = &body[..body.len() - trimmed.len()];
            let bullet = trimmed
                .strip_prefix("• ")
                .or_else(|| trimmed.strip_prefix("◦ "));
            let mut shown = match bullet {
                Some(item) if !self.plain => format!("{indent}- {}", self.inline(item)),
                Some(item) => format!("{indent}{}", self.inline(item)),
                None if self.plain => self.inline(body),
                None => guard_start(&self.inline(body)),
            };
            if quoted.is_some() && !self.plain {
                shown = format!("> {shown}");
            }
            let empty = line.trim().is_empty();
            if let Some((was_empty, was_quoted)) = before {
                if !self.plain && !was_empty && !empty {
                    if was_quoted == quoted.is_some() {
                        // Slack's line breaks stay line breaks.
                        out.push_str("  ");
                    } else {
                        out.push('\n');
                    }
                }
                out.push('\n');
            }
            out.push_str(&shown);
            before = Some((empty, quoted.is_some()));
        }
        out
    }

    fn literal(&self, buffer: &mut String, out: &mut String) {
        let text = decode(buffer);
        buffer.clear();
        if self.plain {
            out.push_str(&text);
        } else {
            out.push_str(&escape_inline(&text));
        }
    }

    fn inline(&self, text: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::new();
        let mut buffer = String::new();
        let mut i = 0;
        let find = |from: usize, wanted: char| {
            chars[from..]
                .iter()
                .position(|c| *c == wanted)
                .map(|n| from + n)
        };
        while i < chars.len() {
            let c = chars[i];
            let between = |end: usize| chars[i + 1..end].iter().collect::<String>();
            if c == '`' {
                if let Some(end) = find(i + 1, '`').filter(|end| *end > i + 1) {
                    self.literal(&mut buffer, &mut out);
                    let code = decode(&between(end));
                    if self.plain {
                        out.push_str(&code);
                    } else {
                        out.push_str(&format!("`{code}`"));
                    }
                    i = end + 1;
                    continue;
                }
            }
            if c == '<' {
                if let Some(end) = find(i + 1, '>') {
                    self.literal(&mut buffer, &mut out);
                    out.push_str(&self.token(&between(end)));
                    i = end + 1;
                    continue;
                }
            }
            if matches!(c, '*' | '_' | '~') {
                if let Some(end) = closing(&chars, i) {
                    self.literal(&mut buffer, &mut out);
                    let inner = self.inline(&between(end));
                    let sign = match c {
                        _ if self.plain => "",
                        '*' => "**",
                        '_' => "_",
                        _ => "~~",
                    };
                    out.push_str(&format!("{sign}{inner}{sign}"));
                    i = end + 1;
                    continue;
                }
            }
            buffer.push(c);
            i += 1;
        }
        self.literal(&mut buffer, &mut out);
        out
    }

    /// What stands between `<` and `>`.
    fn token(&self, inside: &str) -> String {
        let (target, label) = match inside.split_once('|') {
            Some((target, label)) => (target, Some(decode(label))),
            None => (inside, None),
        };
        let words = |text: String| {
            if self.plain {
                text
            } else {
                escape_inline(&text)
            }
        };
        if let Some(id) = target.strip_prefix('@') {
            let name = (self.names)(id).or(label).unwrap_or_else(|| id.to_string());
            return words(format!("@{name}"));
        }
        if let Some(id) = target.strip_prefix('#') {
            return words(format!("#{}", label.unwrap_or_else(|| id.to_string())));
        }
        if let Some(special) = target.strip_prefix('!') {
            if special.starts_with("date^") {
                return words(label.unwrap_or_default());
            }
            let name = label.unwrap_or_else(|| {
                let kind = special.split('^').next().unwrap_or(special);
                format!("@{kind}")
            });
            return words(name);
        }
        let url = decode(target);
        let safe = ["http://", "https://", "mailto:"]
            .iter()
            .any(|scheme| url.starts_with(scheme));
        let label = label.filter(|l| !l.is_empty());
        if !safe {
            return words(label.unwrap_or(url));
        }
        if self.plain {
            return label.unwrap_or(url);
        }
        let shown = escape_inline(&label.unwrap_or_else(|| url.clone()));
        link(&shown, &url)
    }
}

/// Where the style that opens at `at` ends: Slack styles whole words only.
fn closing(chars: &[char], at: usize) -> Option<usize> {
    let sign = chars[at];
    let opens = (at == 0 || !chars[at - 1].is_alphanumeric())
        && chars
            .get(at + 1)
            .is_some_and(|c| !c.is_whitespace() && *c != sign);
    if !opens {
        return None;
    }
    let mut in_token = false;
    for end in at + 1..chars.len() {
        match chars[end] {
            '<' => in_token = true,
            '>' => in_token = false,
            c if c == sign && !in_token => {
                let closes = !chars[end - 1].is_whitespace()
                    && chars.get(end + 1).is_none_or(|c| !c.is_alphanumeric());
                if closes {
                    return Some(end);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(id: &str) -> Option<String> {
        (id == "U1").then(|| "Dana Levi".to_string())
    }

    fn md(text: &str) -> String {
        to_markdown(text, &names)
    }

    #[test]
    fn mentions_channels_and_special_mentions_get_names() {
        assert_eq!(
            md("<@U1> and <@U2|sam>, see <#C9|ops> <!here> <!subteam^S1|@infra>"),
            "@Dana Levi and @sam, see #ops @here @infra"
        );
        assert_eq!(md("<@U3>"), "@U3");
        assert_eq!(
            md("<!date^1766405100^{date_short} at {time}|22 Dec at 14:05>"),
            "22 Dec at 14:05"
        );
        assert_eq!(user_ids("<@U1> <@U2|x> <@U1> <#C1>"), ["U1", "U2"]);
    }

    #[test]
    fn links_become_markdown_links_and_only_safe_ones() {
        assert_eq!(
            md("<https://example.com/a_(b)|the *job*>"),
            "[the \\*job\\*](https://example.com/a_%28b%29)"
        );
        assert_eq!(
            md("<https://example.com/x_y>"),
            "[https://example.com/x_y](https://example.com/x_y)"
        );
        assert_eq!(
            md("<mailto:a@example.com|mail>"),
            "[mail](mailto:a@example.com)"
        );
        assert_eq!(md("<file:///etc/passwd|open me>"), "open me");
    }

    #[test]
    fn styles_quotes_bullets_and_code_are_kept() {
        assert_eq!(md("*bold* _it_ ~gone~"), "**bold** _it_ ~~gone~~");
        assert_eq!(md("a `x &lt; *y*` b"), "a `x < *y*` b");
        assert_eq!(md("```\nif a &amp;&amp; *b*\n```"), "```\nif a && *b*\n```");
        assert_eq!(md("• one\n• two"), "- one  \n- two");
        assert_eq!(md("&gt; quoted\nreply"), "> quoted\n\nreply");
        assert_eq!(md("first\nsecond\n\nthird"), "first  \nsecond\n\nthird");
    }

    #[test]
    fn text_that_looks_like_markdown_or_html_stays_text() {
        assert_eq!(md("# not a heading"), "\\# not a heading");
        assert_eq!(md("&lt;img src=x&gt; [a](b)"), "\\<img src=x> \\[a\\](b)");
        assert_eq!(
            md("2 * 3 and snake_case_name"),
            "2 \\* 3 and snake_case_name"
        );
        assert_eq!(md("title\n==="), "title  \n\\===");
    }

    #[test]
    fn plain_text_has_no_signs() {
        assert_eq!(
            to_plain(
                "*Deploy* <https://example.com|log> &amp; <@U1> `x_y`",
                &names
            ),
            "Deploy log & @Dana Levi x_y"
        );
    }

    #[test]
    fn whatever_would_be_a_link_is_taken_out_unless_it_is_known() {
        let known = HashSet::from(["https://a.example/1".to_string()]);
        for text in [
            "www.evil.example",
            "HTTPS://a.example/1",
            "ftp://evil.example/x",
            "mailto:x@evil.example",
            "https://a.example/1|/../../evil",
            "https://a.example/1[evil]",
        ] {
            assert_eq!(known_links_only(text, &known, "-"), "-", "{text}");
        }
        assert_eq!(
            known_links_only("(https://a.example/1), see www.evil.example.", &known, "-"),
            "(https://a.example/1), see -."
        );
    }

    #[test]
    fn addresses_are_found_in_slack_and_markdown_text() {
        assert_eq!(
            urls("<https://a.example/1|x> [y](https://b.example/2) see http://c.example, https://a.example/1."),
            ["https://a.example/1", "https://b.example/2", "http://c.example"]
        );
    }

    fn model(text: &str) -> String {
        let known = HashSet::from(["https://a.example/1".to_string()]);
        from_model(text, &known, "(gone)")
    }

    #[test]
    fn bold_code_and_lists_of_a_model_are_kept() {
        let kept = "Raise the **upload limit** in `a_*b*` today:\n- one **two**\n  - `x < y`\n2. three\n```yaml\nsize: **50**\n  <b>\n```";
        assert_eq!(model(kept), kept);
        assert_eq!(model("* one\n• two"), "- one\n- two");
    }

    #[test]
    fn everything_else_a_model_writes_stays_text() {
        for (written, shown) in [
            ("# Heading", "\\# Heading"),
            ("- # Heading", "- \\# Heading"),
            ("> quote", "\\> quote"),
            ("title\n===", "title\n\\==="),
            ("<img src=x>", "\\<img src=x>"),
            ("![p](https://a.example/1)", "!\\[p\\](https://a.example/1)"),
            ("[x](https://evil.example)", "\\[x\\]((gone))"),
            ("www.evil.example", "(gone)"),
            ("`https://evil.example/x`", "`(gone)`"),
            ("2 ** 3 and a ` alone", "2 \\*\\* 3 and a \\` alone"),
            ("```\nnever closed", "\\`\\`\\`\nnever closed"),
            ("    indented", "indented"),
        ] {
            assert_eq!(model(written), shown, "{written}");
        }
    }

    #[test]
    fn a_link_to_an_address_of_the_conversation_is_a_link() {
        assert_eq!(
            model("see [the **log**](https://a.example/1)"),
            "see [the \\*\\*log\\*\\*](https://a.example/1)"
        );
    }

    #[test]
    fn a_title_of_a_model_has_no_signs() {
        let known = HashSet::new();
        for (written, shown) in [
            (
                "## **Raise** the `upload_limit` *now*",
                "Raise the upload_limit now",
            ),
            (
                "- [the log](https://evil.example) of 2 * 3",
                "the log of 2 * 3",
            ),
            ("see https://evil.example/a_b", "see (gone)"),
        ] {
            assert_eq!(
                plain_from_model(written, &known, "(gone)"),
                shown,
                "{written}"
            );
        }
    }
}
