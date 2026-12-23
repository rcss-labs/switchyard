//! Atlassian Document Format to Markdown.

use crate::markdown::{code_block, code_span, escape, escape_line_starts, link, quote};
use chrono::DateTime;
use serde_json::Value;

/// Markdown of an ADF document. Jira Server and v2 answers give plain strings.
pub fn to_markdown(node: &Value) -> String {
    match node.as_str() {
        Some(text) => escape_line_starts(&escape(text.trim())),
        None => block(node),
    }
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
    let mut parts = Vec::new();
    for run in nodes.chunk_by(|a, b| is_inline(a) && is_inline(b)) {
        let part = if is_inline(&run[0]) {
            paragraph(run)
        } else {
            block(&run[0])
        };
        if !part.is_empty() {
            parts.push(part);
        }
    }
    parts.join(between)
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
        if matches!(kind(item), "taskList" | "bulletList" | "orderedList") {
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
        let text = blocks(children(item), "\n");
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
    link(url, url)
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
    open: Vec<(Mark, &'static str)>,
    /// White space that waits until it is known which marks end before it.
    space: String,
}

impl Inline {
    fn close_to(&mut self, keep: usize) {
        while self.open.len() > keep {
            match self.open.pop() {
                Some((Mark::Link(url), _)) => {
                    let url = url
                        .replace('(', "%28")
                        .replace(')', "%29")
                        .replace(' ', "%20");
                    self.out.push_str(&format!("]({url})"));
                }
                Some((_, delimiter)) => self.out.push_str(delimiter),
                None => {}
            }
        }
    }

    /// Ends the marks that are not wanted, writes the waiting space and starts the new ones.
    fn switch_to(&mut self, wanted: &[Mark], lead: &str) {
        let same = self
            .open
            .iter()
            .zip(wanted)
            .take_while(|((open, _), want)| open == *want)
            .count();
        self.close_to(same);
        self.out.push_str(&std::mem::take(&mut self.space));
        self.out.push_str(lead);
        for mark in &wanted[same..] {
            let delimiter = match mark {
                Mark::Link(_) => "[",
                Mark::Strong => "**",
                Mark::Em if self.out.ends_with(char::is_alphanumeric) => "*",
                Mark::Em => "_",
                Mark::Strike => "~~",
            };
            self.out.push_str(delimiter);
            self.open.push((mark.clone(), delimiter));
        }
    }

    fn atom(&mut self, text: &str) {
        self.switch_to(&[], "");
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
                line.switch_to(&wanted, &text[..start]);
                if code {
                    line.out.push_str(&code_span(core));
                } else {
                    line.out.push_str(&escape(core));
                }
                line.space = text[start + core.len()..].to_string();
            }
            "hardBreak" => line.atom("  \n"),
            "mention" => line.atom(&escape(attr(node, "text"))),
            "emoji" => line.atom(match attr(node, "text") {
                "" => attr(node, "shortName"),
                text => text,
            }),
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
    line.close_to(0);
    line.out.push_str(&line.space);
    line.out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
