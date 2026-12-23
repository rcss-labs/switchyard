//! Atlassian Document Format to Markdown.

use crate::markdown::{
    code_block, code_span, destination, escape, escape_line_starts, link, quote, ZERO_WIDTH,
};
use chrono::DateTime;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use serde_json::{json, Value};

/// Markdown of an ADF document. Jira Server and v2 answers give plain strings.
pub fn to_markdown(node: &Value) -> String {
    match node.as_str() {
        Some(text) => escape_line_starts(&escape(text.trim())),
        None => block(node),
    }
}

/// A node of the document being written.
struct Node {
    value: Value,
    content: Vec<Value>,
    /// A paragraph made around inline text that stands directly in a list item or quote.
    loose: Option<Vec<Value>>,
}

impl Node {
    fn new(value: Value) -> Self {
        Self {
            value,
            content: Vec::new(),
            loose: None,
        }
    }

    fn kind(&self) -> &str {
        self.value["type"].as_str().unwrap_or("")
    }

    fn takes_inline(&self) -> bool {
        matches!(self.kind(), "paragraph" | "heading" | "codeBlock")
    }

    fn end_loose(&mut self) {
        if let Some(inline) = self.loose.take() {
            self.content
                .push(json!({"type": "paragraph", "content": inline}));
        }
    }

    fn inline(&mut self, node: Value) {
        if self.takes_inline() {
            self.content.push(node);
        } else {
            self.loose.get_or_insert_default().push(node);
        }
    }

    fn block(&mut self, node: Value) {
        self.end_loose();
        self.content.push(node);
    }

    fn finish(mut self) -> Value {
        self.end_loose();
        // Jira wants a list item to start with text, and a table cell to hold some.
        let starts = self.content.first().and_then(|c| c["type"].as_str());
        let unfit = match self.kind() {
            "listItem" => !matches!(starts, Some("paragraph" | "codeBlock")),
            "tableCell" | "tableHeader" => starts.is_none(),
            _ => false,
        };
        if unfit {
            self.content.insert(0, json!({"type": "paragraph"}));
        }
        if self.content.is_empty() && matches!(self.kind(), "paragraph" | "heading") {
            return self.value;
        }
        self.value["content"] = Value::Array(self.content);
        self.value
    }
}

/// A code block is one text, without the line end that closes it.
fn trim_code(content: &mut Vec<Value>) {
    let code: String = content.iter().filter_map(|n| n["text"].as_str()).collect();
    content.clear();
    let code = code.strip_suffix('\n').unwrap_or(&code);
    if !code.is_empty() {
        content.push(json!({"type": "text", "text": code}));
    }
}

/// Jira takes a mark of a kind once; of two links the inner one counts.
fn once_each(marks: &[Value]) -> Vec<Value> {
    let mut kept: Vec<Value> = Vec::new();
    for mark in marks.iter().filter(|m| m["type"] != "") {
        match kept.iter().position(|k| k["type"] == mark["type"]) {
            Some(known) => kept[known] = mark.clone(),
            None => kept.push(mark.clone()),
        }
    }
    kept
}

/// The ADF document of a comment written in Markdown. A new line is a line break, as in a comment
/// field; HTML stays text. Jira allows no heading, quote or rule inside a list item or a quote.
pub fn from_markdown(text: &str) -> Value {
    let mut open = vec![Node::new(json!({"type": "doc", "version": 1}))];
    let mut marks: Vec<Value> = Vec::new();
    // How many texts were written, and how many when each open link began.
    let mut written = 0;
    let mut links: Vec<u32> = Vec::new();
    let mut header = false;
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES;
    for event in Parser::new_ext(text, options) {
        let inside = open
            .iter()
            .any(|n| matches!(n.kind(), "listItem" | "blockquote"));
        let Some(node) = open.last_mut() else {
            break;
        };
        let words = |text: &str, marks: &[Value]| {
            let mut value = json!({"type": "text", "text": text});
            let marks = once_each(marks);
            if !marks.is_empty() {
                value["marks"] = Value::Array(marks);
            }
            value
        };
        match event {
            Event::Start(tag) => {
                let value = match tag {
                    Tag::Paragraph => json!({"type": "paragraph"}),
                    Tag::Heading { level, .. } if !inside => {
                        json!({"type": "heading", "attrs": {"level": level as u8}})
                    }
                    Tag::Heading { .. } => json!({"type": "paragraph"}),
                    // A quote inside a list item or quote gives up its frame.
                    Tag::BlockQuote(_) if inside => json!({"type": ""}),
                    Tag::BlockQuote(_) => json!({"type": "blockquote"}),
                    Tag::CodeBlock(kind) => match kind {
                        CodeBlockKind::Fenced(language) if !language.is_empty() => {
                            json!({"type": "codeBlock", "attrs": {"language": &*language}})
                        }
                        _ => json!({"type": "codeBlock"}),
                    },
                    Tag::List(Some(first)) => {
                        json!({"type": "orderedList", "attrs": {"order": first}})
                    }
                    Tag::List(None) => json!({"type": "bulletList"}),
                    Tag::Item => json!({"type": "listItem"}),
                    Tag::Emphasis => {
                        marks.push(json!({"type": "em"}));
                        continue;
                    }
                    Tag::Strong => {
                        marks.push(json!({"type": "strong"}));
                        continue;
                    }
                    Tag::Strikethrough => {
                        marks.push(json!({"type": "strike"}));
                        continue;
                    }
                    Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                        // A mark without a type stands for a link to nowhere and is left out.
                        marks.push(match &*dest_url {
                            "" => json!({"type": ""}),
                            url => json!({"type": "link", "attrs": {"href": url}}),
                        });
                        links.push(written);
                        continue;
                    }
                    // A table cannot stand in a list item or quote: its rows become lines.
                    Tag::Table(_) if inside => json!({"type": ""}),
                    Tag::Table(_) => json!({"type": "table"}),
                    Tag::TableHead | Tag::TableRow => {
                        header = matches!(tag, Tag::TableHead);
                        match inside {
                            true => json!({"type": "paragraph"}),
                            false => json!({"type": "tableRow"}),
                        }
                    }
                    Tag::TableCell if inside => {
                        if !node.content.is_empty() {
                            node.inline(words(" | ", &[]));
                        }
                        continue;
                    }
                    Tag::TableCell if header => json!({"type": "tableHeader"}),
                    Tag::TableCell => json!({"type": "tableCell"}),
                    _ => continue,
                };
                node.end_loose();
                open.push(Node::new(value));
            }
            Event::End(end) => match end {
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                    marks.pop();
                }
                TagEnd::Link | TagEnd::Image => {
                    // Without words of its own a link shows its address.
                    if links.pop() == Some(written) {
                        let url = marks.last().and_then(|m| m["attrs"]["href"].as_str());
                        if let Some(url) = url.map(str::to_string) {
                            node.inline(words(&url, &marks));
                            written += 1;
                        }
                    }
                    marks.pop();
                }
                TagEnd::TableCell if inside => {}
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::BlockQuote(_)
                | TagEnd::CodeBlock
                | TagEnd::List(_)
                | TagEnd::Item
                | TagEnd::Table
                | TagEnd::TableHead
                | TagEnd::TableRow
                | TagEnd::TableCell => {
                    let Some(mut done) = open.pop() else {
                        continue;
                    };
                    let Some(parent) = open.last_mut() else {
                        break;
                    };
                    if done.kind() == "codeBlock" {
                        trim_code(&mut done.content);
                    }
                    if done.kind().is_empty() {
                        done.end_loose();
                        for child in done.content {
                            parent.block(child);
                        }
                    } else if done.kind() != "blockquote"
                        || !done.content.is_empty()
                        || done.loose.is_some()
                    {
                        parent.block(done.finish());
                    }
                }
                _ => {}
            },
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                // A code block comes line by line; only its last line end is left out.
                let text = if node.kind() == "codeBlock" {
                    &*text
                } else {
                    text.trim_end_matches('\n')
                };
                if !text.is_empty() {
                    node.inline(words(text, &marks));
                    written += 1;
                }
            }
            Event::Code(code) => {
                // Code takes no other mark but a link.
                let mut kept: Vec<Value> = once_each(&marks)
                    .iter()
                    .filter(|m| m["type"] == "link")
                    .cloned()
                    .collect();
                kept.push(json!({"type": "code"}));
                node.inline(words(&code, &kept));
                written += 1;
            }
            Event::SoftBreak | Event::HardBreak => node.inline(json!({"type": "hardBreak"})),
            Event::Rule if !inside => node.block(json!({"type": "rule"})),
            _ => {}
        }
    }
    let doc = open.swap_remove(0);
    doc.finish()
}

fn kind(node: &Value) -> &str {
    node["type"].as_str().unwrap_or("")
}

fn children(node: &Value) -> &[Value] {
    node["content"].as_array().map_or(&[], Vec::as_slice)
}

fn attr<'a>(node: &'a Value, name: &str) -> &'a str {
    node["attrs"][name].as_str().unwrap_or("")
}

fn is_inline(node: &Value) -> bool {
    matches!(
        kind(node),
        "text"
            | "hardBreak"
            | "mention"
            | "emoji"
            | "date"
            | "status"
            | "inlineCard"
            | "mediaInline"
    ) || (children(node).is_empty() && !node["attrs"]["text"].is_null())
}

/// The content of a node: runs of inline nodes are one paragraph each, blocks stand apart.
fn blocks(nodes: &[Value], between: &str) -> String {
    let parts: Vec<String> = parts(nodes).into_iter().map(|(_, part)| part).collect();
    parts.join(between)
}

fn is_list(node: &Value) -> bool {
    matches!(
        kind(node),
        "bulletList" | "orderedList" | "taskList" | "decisionList"
    )
}

/// The blocks of a list item: paragraphs stand apart, a list follows its text directly.
fn item_text(nodes: &[Value]) -> String {
    let mut out = String::new();
    for (list, part) in parts(nodes) {
        if !out.is_empty() {
            out.push_str(if list { "\n" } else { "\n\n" });
        }
        out.push_str(&part);
    }
    out
}

/// Each block of `nodes` that says something, and whether it is a list.
fn parts(nodes: &[Value]) -> Vec<(bool, String)> {
    let mut parts = Vec::new();
    for run in nodes.chunk_by(|a, b| is_inline(a) && is_inline(b)) {
        let part = if is_inline(&run[0]) {
            paragraph(run)
        } else {
            block(&run[0])
        };
        if !part.is_empty() {
            parts.push((is_list(&run[0]), part));
        }
    }
    parts
}

fn paragraph(nodes: &[Value]) -> String {
    escape_line_starts(inline(nodes).trim())
}

fn block(node: &Value) -> String {
    let content = children(node);
    match kind(node) {
        "paragraph" => paragraph(content),
        "heading" => {
            let level = node["attrs"]["level"].as_u64().unwrap_or(1).clamp(1, 6);
            let text = inline(content).replace("  \n", " ");
            match text.trim() {
                "" => String::new(),
                text => format!("{} {text}", "#".repeat(level as usize)),
            }
        }
        "bulletList" | "decisionList" | "taskList" => list(node, None),
        "orderedList" => list(node, Some(node["attrs"]["order"].as_u64().unwrap_or(1))),
        "codeBlock" => {
            let code: String = content.iter().filter_map(|n| n["text"].as_str()).collect();
            code_block(&code, attr(node, "language"))
        }
        "blockquote" => quote(&blocks(content, "\n\n")),
        "panel" => {
            let title = match attr(node, "panelType") {
                "warning" => "Warning",
                "error" => "Error",
                "success" => "Success",
                "note" => "Note",
                _ => "Info",
            };
            quote(&format!("**{title}**\n\n{}", blocks(content, "\n\n")))
        }
        "expand" | "nestedExpand" => {
            let body = blocks(content, "\n\n");
            match attr(node, "title") {
                "" => body,
                title => format!("**{}**\n\n{body}", escape(title)),
            }
        }
        "rule" => "---".into(),
        "table" => table(content),
        "blockCard" | "embedCard" => card(node),
        "media" => media(node),
        "mediaSingle" | "mediaGroup" => blocks_of_media(content),
        _ if is_inline(node) => paragraph(std::slice::from_ref(node)),
        _ => blocks(content, "\n\n"),
    }
}

fn blocks_of_media(content: &[Value]) -> String {
    let parts: Vec<String> = content
        .iter()
        .map(block)
        .filter(|p| !p.is_empty())
        .collect();
    parts.join(" ")
}

fn list(node: &Value, first: Option<u64>) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut number = first.unwrap_or(0);
    let mut indent = 2;
    for item in children(node) {
        // A task list holds its sublists next to its items.
        if is_list(item) {
            lines.push(indented(&block(item), indent, indent));
            continue;
        }
        let marker = match first {
            Some(_) => {
                number += 1;
                format!("{}. ", number - 1)
            }
            None => "- ".into(),
        };
        indent = marker.len();
        let task = match (kind(item), attr(item, "state")) {
            ("taskItem" | "blockTaskItem", "DONE") => "[x] ",
            ("taskItem" | "blockTaskItem", _) => "[ ] ",
            _ => "",
        };
        let text = item_text(children(item));
        lines.push(format!("{marker}{task}{}", indented(&text, 0, indent)));
    }
    lines.join("\n")
}

/// Indents the first line by `first` spaces and every other line by `rest`.
fn indented(text: &str, first: usize, rest: usize) -> String {
    let lines: Vec<String> = text
        .lines()
        .enumerate()
        .map(|(i, line)| match (i, line.is_empty()) {
            (_, true) => String::new(),
            (0, _) => format!("{}{line}", " ".repeat(first)),
            _ => format!("{}{line}", " ".repeat(rest)),
        })
        .collect();
    lines.join("\n")
}

fn table(rows: &[Value]) -> String {
    let cells = |row: &Value| -> Vec<String> {
        let mut out = Vec::new();
        for cell in children(row) {
            let text = blocks(children(cell), " ")
                .replace("  \n", " ")
                .replace('\n', " ")
                .replace("\\|", "|")
                .replace('|', "\\|");
            out.push(text);
            let span = cell["attrs"]["colspan"].as_u64().unwrap_or(1).min(20);
            out.extend((1..span).map(|_| String::new()));
        }
        out
    };
    let Some(first) = rows.first() else {
        return String::new();
    };
    let has_header = children(first).iter().all(|c| kind(c) == "tableHeader");
    let mut grid: Vec<Vec<String>> = rows.iter().map(cells).collect();
    let width = grid.iter().map(Vec::len).max().unwrap_or(0).max(1);
    if !has_header {
        grid.insert(0, Vec::new());
    }
    let mut lines = Vec::new();
    for (i, mut row) in grid.into_iter().enumerate() {
        row.resize(width, String::new());
        let row: Vec<&str> = row
            .iter()
            .map(|c| if c.is_empty() { " " } else { c })
            .collect();
        lines.push(format!("| {} |", row.join(" | ")));
        if i == 0 {
            lines.push(format!("|{}", " --- |".repeat(width)));
        }
    }
    lines.join("\n")
}

fn card(node: &Value) -> String {
    let url = match attr(node, "url") {
        "" => node["attrs"]["data"]["url"].as_str().unwrap_or(""),
        url => url,
    };
    if url.is_empty() {
        let name = node["attrs"]["data"]["name"].as_str().unwrap_or("");
        return escape(name);
    }
    link(&escape(url), url)
}

fn media(node: &Value) -> String {
    let name = [attr(node, "alt"), attr(node, "__fileName")]
        .into_iter()
        .find(|n| !n.is_empty())
        .unwrap_or("picture");
    match attr(node, "url") {
        "" => escape(name),
        url => link(&escape(name), url),
    }
}

/// A mark that wraps text, outermost first.
#[derive(Clone, PartialEq)]
enum Mark {
    Link(String),
    Strong,
    Em,
    Strike,
}

fn marks(node: &Value) -> (Vec<Mark>, bool) {
    let all = node["marks"].as_array().map_or(&[][..], Vec::as_slice);
    let has = |name: &str| all.iter().any(|m| kind(m) == name);
    let mut out = Vec::new();
    if let Some(mark) = all.iter().find(|m| kind(m) == "link") {
        out.push(Mark::Link(attr(mark, "href").to_string()));
    }
    for (name, mark) in [
        ("strong", Mark::Strong),
        ("em", Mark::Em),
        ("strike", Mark::Strike),
    ] {
        if has(name) {
            out.push(mark);
        }
    }
    (out, has("code"))
}

/// Text being written, with the marks that are open in it.
#[derive(Default)]
struct Inline {
    out: String,
    /// The open marks, their signs and where the signs were written.
    open: Vec<(Mark, &'static str, usize)>,
    /// White space that waits until it is known which marks end before it.
    space: String,
}

/// Punctuation next to an emphasis sign can keep Markdown from seeing it.
fn is_punctuation(c: char) -> bool {
    !c.is_alphanumeric() && !c.is_whitespace() && c != ZERO_WIDTH
}

impl Inline {
    /// `next` is what will follow the closing signs.
    fn close_to(&mut self, keep: usize, next: Option<char>) {
        let before_word = next.is_some_and(char::is_alphanumeric);
        while self.open.len() > keep {
            let Some((mark, mut sign, at)) = self.open.pop() else {
                break;
            };
            if let Mark::Link(url) = mark {
                self.out.push_str(&format!("]({})", destination(&url)));
                continue;
            }
            if before_word && self.out.ends_with(is_punctuation) {
                self.out.push(ZERO_WIDTH);
            }
            // `_` means nothing inside a word.
            if sign == "_" && (before_word || self.out[..at].ends_with(char::is_alphanumeric)) {
                self.out.replace_range(at..at + 1, "*");
                sign = "*";
            }
            self.out.push_str(sign);
        }
    }

    /// Ends the marks that are not wanted, writes the waiting space and starts the new ones
    /// before a text that begins with `first`.
    fn switch_to(&mut self, wanted: &[Mark], lead: &str, first: Option<char>) {
        let same = self
            .open
            .iter()
            .zip(wanted)
            .take_while(|((open, ..), want)| open == *want)
            .count();
        let next = self.space.chars().chain(lead.chars()).next().or(first);
        self.close_to(same, next);
        self.out.push_str(&std::mem::take(&mut self.space));
        self.out.push_str(lead);
        let after_word = self.out.ends_with(char::is_alphanumeric);
        let mut emphasis = false;
        for mark in &wanted[same..] {
            let sign = match mark {
                Mark::Link(_) => "[",
                Mark::Strong => "**",
                Mark::Em => "_",
                Mark::Strike => "~~",
            };
            emphasis |= !matches!(mark, Mark::Link(_));
            self.open.push((mark.clone(), sign, self.out.len()));
            self.out.push_str(sign);
        }
        if emphasis && after_word && first.is_some_and(is_punctuation) {
            self.out.push(ZERO_WIDTH);
        }
    }

    fn atom(&mut self, text: &str) {
        self.switch_to(&[], "", text.chars().next());
        self.out.push_str(text);
    }
}

fn inline(nodes: &[Value]) -> String {
    let mut line = Inline::default();
    for node in nodes {
        match kind(node) {
            "text" => {
                let text = node["text"].as_str().unwrap_or("");
                let core = text.trim();
                if core.is_empty() {
                    line.space.push_str(text);
                    continue;
                }
                let start = text.len() - text.trim_start().len();
                let (wanted, code) = marks(node);
                let written = if code { code_span(core) } else { escape(core) };
                // An escaped sign is punctuation to Markdown as well.
                let first = if code { Some('`') } else { core.chars().next() };
                line.switch_to(&wanted, &text[..start], first);
                line.out.push_str(&written);
                line.space = text[start + core.len()..].to_string();
            }
            "hardBreak" => line.atom("  \n"),
            "mention" => line.atom(&escape(attr(node, "text"))),
            "emoji" => line.atom(&escape(match attr(node, "text") {
                "" => attr(node, "shortName"),
                text => text,
            })),
            "date" => {
                let day = attr(node, "timestamp")
                    .parse()
                    .ok()
                    .and_then(DateTime::from_timestamp_millis)
                    .map(|t| t.format("%Y-%m-%d").to_string())
                    .unwrap_or_default();
                line.atom(&day);
            }
            "status" => match attr(node, "text") {
                "" => {}
                text => line.atom(&format!("**{}**", escape(text))),
            },
            "inlineCard" => line.atom(&card(node)),
            "mediaInline" => line.atom(&media(node)),
            _ if !children(node).is_empty() => line.atom(&inline(children(node))),
            _ => line.atom(&escape(
                node["text"].as_str().unwrap_or_else(|| attr(node, "text")),
            )),
        }
    }
    line.close_to(0, None);
    line.out.push_str(&line.space);
    line.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(content: Value) -> String {
        to_markdown(&json!({"type": "doc", "version": 1, "content": content}))
    }

    fn text(text: &str) -> Value {
        json!({"type": "text", "text": text})
    }

    fn marked(text: &str, marks: &[&str]) -> Value {
        let marks: Vec<Value> = marks.iter().map(|m| json!({"type": m})).collect();
        json!({"type": "text", "text": text, "marks": marks})
    }

    fn paragraph(content: &[Value]) -> Value {
        json!({"type": "paragraph", "content": content})
    }

    fn item(content: &[Value]) -> Value {
        json!({"type": "listItem", "content": content})
    }

    #[test]
    fn headings_paragraphs_breaks_and_rules() {
        let md = doc(json!([
            {"type": "heading", "attrs": {"level": 2}, "content": [text("Why")]},
            paragraph(&[text("one"), json!({"type": "hardBreak"}), text("two")]),
            {"type": "rule"},
            {"type": "paragraph"},
            paragraph(&[text("three")]),
        ]));
        assert_eq!(md, "## Why\n\none  \ntwo\n\n---\n\nthree");
    }

    #[test]
    fn every_mark() {
        let md = doc(json!([paragraph(&[
            marked("bold ", &["strong"]),
            marked("both", &["strong", "em"]),
            text(" "),
            marked("gone", &["strike"]),
            text(" "),
            marked("a*b `c`", &["code"]),
            text(" "),
            marked("plain", &["underline"]),
            text(" "),
            json!({"type": "text", "text": "here", "marks": [
                {"type": "link", "attrs": {"href": "https://example.test/a"}}]}),
        ])]));
        assert_eq!(
            md,
            "**bold _both_** ~~gone~~ `` a*b `c` `` plain [here](https://example.test/a)"
        );
    }

    #[test]
    fn text_that_looks_like_markdown_is_escaped() {
        let md = doc(json!([
            paragraph(&[text("# not a heading")]),
            paragraph(&[text("- not a list")]),
            paragraph(&[text("12. not a number")]),
            paragraph(&[text("> not a quote")]),
            paragraph(&[text("*a* [b](c) <i> `d` ~e~ x\\y snake_case _f_")]),
            paragraph(&[text("see https://example.test/a_b__c now")]),
        ]));
        assert_eq!(
            md,
            "\\# not a heading\n\n\\- not a list\n\n12\\. not a number\n\n\\> not a quote\n\n\
             \\*a\\* \\[b\\](c) \\<i> \\`d\\` \\~e\\~ x\\\\y snake_case \\_f\\_\n\n\
             see https://example.test/a_b__c now"
        );
        assert_eq!(to_markdown(&json!("# old *style*")), "\\# old \\*style\\*");
    }

    #[test]
    fn nested_bullet_numbered_task_and_decision_lists() {
        let md = doc(json!([
            {"type": "bulletList", "content": [
                item(&[paragraph(&[text("a")]), json!({"type": "orderedList", "attrs": {"order": 3},
                    "content": [item(&[paragraph(&[text("a1")])]), item(&[paragraph(&[text("a2")])])]})]),
                item(&[paragraph(&[text("b")])]),
            ]},
            {"type": "taskList", "content": [
                {"type": "taskItem", "attrs": {"state": "DONE"}, "content": [text("done")]},
                {"type": "taskList", "content": [
                    {"type": "taskItem", "attrs": {"state": "TODO"}, "content": [text("sub")]}]},
                {"type": "taskItem", "attrs": {"state": "TODO"}, "content": [text("open")]},
            ]},
            {"type": "decisionList", "content": [
                {"type": "decisionItem", "content": [text("decided")]}]},
        ]));
        assert_eq!(
            md,
            "- a\n  3. a1\n  4. a2\n- b\n\n- [x] done\n  - [ ] sub\n- [ ] open\n\n- decided"
        );
    }

    #[test]
    fn code_blocks_quotes_panels_and_expands() {
        let md = doc(json!([
            {"type": "codeBlock", "attrs": {"language": "rust"}, "content": [text("let a = *b;\n```")]},
            {"type": "blockquote", "content": [paragraph(&[text("said")]), paragraph(&[text("twice")])]},
            {"type": "panel", "attrs": {"panelType": "warning"}, "content": [paragraph(&[text("hot")])]},
            {"type": "panel", "attrs": {"panelType": "info"}, "content": [paragraph(&[text("note")])]},
            {"type": "expand", "attrs": {"title": "More"}, "content": [paragraph(&[text("hidden")])]},
        ]));
        assert_eq!(
            md,
            "````rust\nlet a = *b;\n```\n````\n\n> said\n>\n> twice\n\n> **Warning**\n>\n> hot\n\n\
             > **Info**\n>\n> note\n\n**More**\n\nhidden"
        );
    }

    #[test]
    fn tables() {
        let cell = |kind: &str, content: Value| json!({"type": kind, "content": content});
        let row = |cells: Vec<Value>| json!({"type": "tableRow", "content": cells});
        let md = doc(json!([{"type": "table", "content": [
            row(vec![cell("tableHeader", json!([paragraph(&[text("Name")])])),
                     cell("tableHeader", json!([paragraph(&[text("Value")])]))]),
            row(vec![cell("tableCell", json!([paragraph(&[text("a|b")])])),
                     cell("tableCell", json!([paragraph(&[text("x")]), {"type": "bulletList",
                        "content": [item(&[paragraph(&[text("y")])])]}]))]),
        ]}]));
        assert_eq!(md, "| Name | Value |\n| --- | --- |\n| a\\|b | x - y |");

        let headless = doc(json!([{"type": "table", "content": [
            row(vec![cell("tableCell", json!([paragraph(&[text("a")])]))])]}]));
        assert_eq!(headless, "|   |\n| --- |\n| a |");
    }

    #[test]
    fn inline_nodes_cards_and_media() {
        let md = doc(json!([
            paragraph(&[
                json!({"type": "mention", "attrs": {"id": "1", "text": "@Dana"}}),
                text(" "),
                json!({"type": "emoji", "attrs": {"shortName": ":tada:", "text": "🎉"}}),
                json!({"type": "emoji", "attrs": {"shortName": ":custom:"}}),
                text(" "),
                json!({"type": "date", "attrs": {"timestamp": "1798070400000"}}),
                text(" "),
                json!({"type": "status", "attrs": {"text": "AT RISK", "color": "red"}}),
                text(" "),
                json!({"type": "inlineCard", "attrs": {"url": "https://example.test/c"}}),
            ]),
            {"type": "blockCard", "attrs": {"url": "https://example.test/b"}},
            {"type": "mediaSingle", "content": [
                {"type": "media", "attrs": {"type": "file", "id": "x", "alt": "graph.png"}}]},
            {"type": "mediaGroup", "content": [
                {"type": "media", "attrs": {"type": "file", "id": "y"}},
                {"type": "media", "attrs": {"type": "external", "url": "https://example.test/p.png"}}]},
        ]));
        assert_eq!(
            md,
            "@Dana 🎉:custom: 2026-12-24 **AT RISK** \
             [https://example.test/c](https://example.test/c)\n\n\
             [https://example.test/b](https://example.test/b)\n\ngraph.png\n\n\
             picture [picture](https://example.test/p.png)"
        );
    }

    #[test]
    fn unknown_nodes_keep_their_text() {
        let md = doc(json!([
            {"type": "somethingNew", "content": [paragraph(&[text("kept")])]},
            paragraph(&[json!({"type": "newInline", "attrs": {"text": "also"}})]),
            {"type": "layoutSection", "content": [
                {"type": "layoutColumn", "content": [paragraph(&[text("left")])]},
                {"type": "layoutColumn", "content": [paragraph(&[text("right")])]}]},
        ]));
        assert_eq!(md, "kept\n\nalso\n\nleft\n\nright");
    }

    #[test]
    fn emoji_and_link_addresses_cannot_break_out() {
        let md = doc(json!([paragraph(&[
            json!({"type": "emoji", "attrs": {"text": "<img>[x]"}}),
            text(" "),
            json!({"type": "text", "text": "here", "marks": [
                {"type": "link", "attrs": {"href": "https://a.test/>\n<b>"}}]}),
            text(" "),
            json!({"type": "inlineCard", "attrs": {"url": "https://a.test/](x)"}}),
        ])]));
        assert_eq!(
            md,
            "\\<img>\\[x\\] [here](https://a.test/%3E%0A%3Cb%3E) \
             [https://a.test/\\](x)](https://a.test/]%28x%29)"
        );
    }

    #[test]
    fn emphasis_next_to_a_word_still_renders() {
        let one = |content: &[Value]| doc(json!([paragraph(content)]));
        assert_eq!(
            one(&[marked("un", &["em"]), text("believable")]),
            "*un*believable"
        );
        assert_eq!(one(&[text("un"), marked("even", &["em"])]), "un*even*");
        // A zero width space keeps the sign between punctuation and a letter working.
        assert_eq!(
            one(&[marked("Note:", &["strong"]), text("text")]),
            "**Note:\u{200b}**text"
        );
        assert_eq!(
            one(&[text("see"), marked("(1)", &["strong"])]),
            "see**\u{200b}(1)**"
        );
    }

    #[test]
    fn paragraphs_of_one_list_item_stay_apart() {
        let md = doc(json!([{"type": "bulletList", "content": [
            item(&[paragraph(&[text("one")]), paragraph(&[text("two")])]),
            item(&[paragraph(&[text("three")])]),
        ]}]));
        assert_eq!(md, "- one\n\n  two\n- three");
    }

    fn written(markdown: &str) -> Value {
        let mut doc = from_markdown(markdown);
        assert_eq!((&doc["type"], &doc["version"]), (&json!("doc"), &json!(1)));
        doc["content"].take()
    }

    #[test]
    fn a_comment_keeps_paragraphs_lists_code_links_and_marks() {
        let link = |href: &str| json!({"type": "link", "attrs": {"href": href}});
        assert_eq!(
            written(
                "one **bold** _it_ ~~gone~~ `a*b`\ntwo [here](https://x.test/a)\n\n\
                 - first\n- second\n  1. deep\n\n```rust\nlet a = 1;\n```"
            ),
            json!([
                paragraph(&[
                    text("one "),
                    marked("bold", &["strong"]),
                    text(" "),
                    marked("it", &["em"]),
                    text(" "),
                    marked("gone", &["strike"]),
                    text(" "),
                    marked("a*b", &["code"]),
                    json!({"type": "hardBreak"}),
                    text("two "),
                    json!({"type": "text", "text": "here", "marks": [link("https://x.test/a")]}),
                ]),
                {"type": "bulletList", "content": [
                    item(&[paragraph(&[text("first")])]),
                    item(&[paragraph(&[text("second")]), json!({"type": "orderedList",
                        "attrs": {"order": 1},
                        "content": [item(&[paragraph(&[text("deep")])])]})]),
                ]},
                {"type": "codeBlock", "attrs": {"language": "rust"},
                 "content": [text("let a = 1;")]},
            ])
        );
    }

    #[test]
    fn what_jira_cannot_nest_is_flattened_and_html_stays_text() {
        assert_eq!(
            written("> # Head\n> > inner\n\n- ## in a list\n\n<b>x</b>"),
            json!([
                {"type": "blockquote", "content": [
                    paragraph(&[text("Head")]), paragraph(&[text("inner")])]},
                {"type": "bulletList", "content": [item(&[paragraph(&[text("in a list")])])]},
                paragraph(&[text("<b>"), text("x"), text("</b>")]),
            ])
        );
    }

    #[test]
    fn nothing_is_written_that_jira_refuses() {
        let empty = json!({"type": "paragraph"});
        assert_eq!(
            written("-\n- - deep\n\n>\n\ntext"),
            json!([
                {"type": "bulletList", "content": [
                    item(std::slice::from_ref(&empty)),
                    item(&[empty, json!({"type": "bulletList",
                        "content": [item(&[paragraph(&[text("deep")])])]})]),
                ]},
                paragraph(&[text("text")]),
            ])
        );
        let link = |href: &str| json!({"type": "link", "attrs": {"href": href}});
        assert_eq!(
            written("**a __b__** [![c](https://x.test/i)](https://x.test/l) ![](https://x.test/p)"),
            json!([paragraph(&[
                marked("a ", &["strong"]),
                marked("b", &["strong"]),
                text(" "),
                json!({"type": "text", "text": "c", "marks": [link("https://x.test/i")]}),
                text(" "),
                json!({"type": "text", "text": "https://x.test/p",
                       "marks": [link("https://x.test/p")]}),
            ])])
        );
    }

    #[test]
    fn a_table_is_a_table_and_in_a_list_its_rows_are_lines() {
        let cell =
            |kind: &str, words: &str| json!({"type": kind, "content": [paragraph(&[text(words)])]});
        assert_eq!(
            written("| a | b |\n|---|---|\n| 1 |   |"),
            json!([{"type": "table", "content": [
                {"type": "tableRow", "content": [cell("tableHeader", "a"), cell("tableHeader", "b")]},
                {"type": "tableRow", "content": [
                    cell("tableCell", "1"),
                    {"type": "tableCell", "content": [{"type": "paragraph"}]}]},
            ]}])
        );
        assert_eq!(
            written("- | a | b |\n  |---|---|\n  | 1 | 2 |"),
            json!([{"type": "bulletList", "content": [item(&[
                paragraph(&[text("a"), text(" | "), text("b")]),
                paragraph(&[text("1"), text(" | "), text("2")]),
            ])]}])
        );
    }
}
