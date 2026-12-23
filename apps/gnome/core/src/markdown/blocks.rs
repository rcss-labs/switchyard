//! Markdown read into blocks, one widget each: what a ticket, a pull request or a brief is made of.

use super::escape;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

/// Which side a paragraph starts on is its own: a Hebrew one in an English ticket is aligned right.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub rtl: bool,
    pub kind: Kind,
}

/// Every `String` but the text and language of code is Pango markup, with the outside text escaped.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Text(String),
    Heading(u8, String),
    Code {
        language: String,
        text: String,
    },
    Quote(Option<Callout>, Vec<Block>),
    List(Vec<Item>),
    /// The first row is the header.
    Table {
        aligns: Vec<Align>,
        rows: Vec<Vec<String>>,
    },
    Rule,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub rtl: bool,
    pub marker: Marker,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Bullet,
    Number(u64),
    Task(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
}

/// A Jira panel: a quote that starts with its name in bold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Callout {
    Info,
    Note,
    Warning,
    Success,
    Error,
}

/// What a link in outside text may open, after a click.
pub fn opens_from_text(url: &str) -> bool {
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || "\"'<>".contains(c))
    {
        return false;
    }
    let start = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| start.starts_with(scheme))
}

/// Deeper quotes and lists stay where they are: outside text must not nest widgets without end.
const MAX_DEPTH: usize = 8;
/// A very long text becomes plain from here on, so that the page stays quick.
const MAX_BLOCKS: usize = 10_000;
/// The longest text one label gets.
pub const PIECE: usize = 4_000;

fn clean(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|&c| c >= ' ' || c == '\n' || c == '\t')
        .collect();
    escape(&kept).replace('"', "&quot;")
}

/// The first letter with a direction decides, as `dir="auto"` does.
pub fn is_rtl(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

/// The words of a piece of our own markup.
fn words(markup: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in markup.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

/// A very long text in pieces of about `PIECE`, so that it can be shown one part at a time. It is
/// cut between words where no markup is open; a stretch without such a place loses its formatting.
fn pieces(markup: &str) -> Vec<String> {
    let mut out = Vec::new();
    if markup.is_empty() {
        return out;
    }
    let (mut start, mut safe, mut open, mut tag) = (0, None, 0usize, None);
    for (at, c) in markup.char_indices() {
        match c {
            '<' => tag = Some(at),
            '>' => match tag.take() {
                Some(from) if markup[from..].starts_with("</") => open = open.saturating_sub(1),
                Some(_) => open += 1,
                None => {}
            },
            ' ' | '\n' if open == 0 && tag.is_none() => safe = Some(at),
            _ => {}
        }
        if at - start >= PIECE {
            if let Some(cut) = safe.take() {
                push_piece(&mut out, &markup[start..cut]);
                start = cut + 1;
            }
        }
    }
    push_piece(&mut out, &markup[start..]);
    out
}

fn push_piece(out: &mut Vec<String>, piece: &str) {
    if piece.len() <= 2 * PIECE {
        out.push(piece.to_string());
        return;
    }
    let plain = words(piece);
    let mut rest = plain.as_str();
    while !rest.is_empty() {
        let mut cut = PIECE.min(rest.len());
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        out.push(clean(&rest[..cut]));
        rest = &rest[cut..];
    }
}

/// A very long cell goes on in rows below, under its column, so that no label is huge.
fn push_row(rows: &mut Vec<Vec<String>>, row: Vec<String>) {
    if row.iter().all(|cell| cell.len() <= PIECE) {
        rows.push(row);
        return;
    }
    let parts: Vec<Vec<String>> = row.iter().map(|cell| pieces(cell)).collect();
    let height = parts.iter().map(Vec::len).max().unwrap_or(1);
    for at in 0..height {
        rows.push(
            parts
                .iter()
                .map(|cell| cell.get(at).cloned().unwrap_or_default())
                .collect(),
        );
    }
}

enum Frame {
    Root(Vec<Block>),
    Quote(Vec<Block>),
    List(Option<u64>, Vec<Item>),
    Item(Marker, Vec<Block>),
}

struct Builder {
    stack: Vec<Frame>,
    /// Which of the open quotes, lists and items got a frame of their own.
    framed: Vec<bool>,
    inline: String,
    /// The text of the open code block.
    code: Option<(String, String)>,
    table: Option<(Vec<Align>, Vec<Vec<String>>)>,
    row: Vec<String>,
    /// Where each open link ends: `None` for one that may not be opened.
    links: Vec<Option<String>>,
    in_link: usize,
    /// Where the open picture's name starts in `inline`.
    pictures: Vec<usize>,
    count: usize,
}

impl Builder {
    fn push(&mut self, kind: Kind, rtl: bool) {
        self.count += 1;
        match self.stack.last_mut() {
            Some(Frame::Root(blocks) | Frame::Quote(blocks) | Frame::Item(_, blocks)) => {
                blocks.push(Block { rtl, kind })
            }
            // Words between two items, which the parser does not produce.
            Some(Frame::List(..)) | None => {}
        }
    }

    fn flush(&mut self) {
        let markup = std::mem::take(&mut self.inline);
        for piece in pieces(markup.trim_matches('\n')) {
            let rtl = is_rtl(&words(&piece));
            self.push(Kind::Text(piece), rtl);
        }
    }

    fn open(&mut self, frame: Frame) {
        let depth = self
            .stack
            .iter()
            .filter(|f| matches!(f, Frame::Quote(_) | Frame::List(..)))
            .count();
        let fits = match frame {
            // An item belongs to its list.
            Frame::Item(..) => matches!(self.stack.last(), Some(Frame::List(..))),
            _ => depth < MAX_DEPTH,
        };
        self.framed.push(fits);
        if fits {
            self.stack.push(frame);
        }
    }

    fn close(&mut self) {
        self.flush();
        if self.framed.pop() == Some(true) {
            self.close_frame();
        }
    }

    fn close_frame(&mut self) {
        match self.stack.pop() {
            Some(Frame::Quote(mut blocks)) => {
                let callout = take_callout(&mut blocks);
                let rtl = blocks.first().is_some_and(|b| b.rtl);
                self.push(Kind::Quote(callout, blocks), rtl);
            }
            Some(Frame::List(_, items)) => {
                let rtl = items.first().is_some_and(|i| i.rtl);
                self.push(Kind::List(items), rtl);
            }
            Some(Frame::Item(marker, blocks)) => {
                if let Some(Frame::List(_, items)) = self.stack.last_mut() {
                    let rtl = blocks.first().is_some_and(|b| b.rtl);
                    items.push(Item {
                        rtl,
                        marker,
                        blocks,
                    });
                }
            }
            root => self.stack.extend(root),
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph | Tag::Heading { .. } | Tag::HtmlBlock => self.flush(),
            Tag::BlockQuote(_) => {
                self.flush();
                self.open(Frame::Quote(Vec::new()));
            }
            Tag::List(first) => {
                self.flush();
                self.open(Frame::List(first, Vec::new()));
            }
            Tag::Item => {
                self.flush();
                self.count += 1;
                let marker = match self.stack.last_mut() {
                    Some(Frame::List(Some(number), _)) => {
                        *number += 1;
                        Marker::Number(*number - 1)
                    }
                    _ => Marker::Bullet,
                };
                self.open(Frame::Item(marker, Vec::new()));
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                let language = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split([' ', ',']).next().unwrap_or("").to_string()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((language, String::new()));
            }
            Tag::Table(aligns) => {
                self.flush();
                let aligns = aligns
                    .into_iter()
                    .map(|a| match a {
                        Alignment::Center => Align::Center,
                        Alignment::Right => Align::End,
                        _ => Align::Start,
                    })
                    .collect();
                self.table = Some((aligns, Vec::new()));
            }
            Tag::TableHead | Tag::TableRow => self.row.clear(),
            Tag::Emphasis => self.inline.push_str("<i>"),
            Tag::Strong => self.inline.push_str("<b>"),
            Tag::Strikethrough => self.inline.push_str("<s>"),
            Tag::Link { dest_url, .. } => self.link(&dest_url),
            Tag::Image { dest_url, .. } => {
                self.link(&dest_url);
                self.pictures.push(self.inline.len());
            }
            _ => {}
        }
    }

    fn link(&mut self, url: &str) {
        self.in_link += 1;
        // Pango has no link inside a link: the outer one wins.
        let end = if self.in_link > 1 {
            None
        } else if opens_from_text(url) {
            self.inline
                .push_str(&format!("<a href=\"{}\">", clean(url)));
            Some("</a>".to_string())
        } else if url.is_empty() {
            None
        } else {
            Some(format!(" ({})", clean(url)))
        };
        self.links.push(end);
    }

    fn link_end(&mut self) {
        self.in_link = self.in_link.saturating_sub(1);
        if let Some(Some(end)) = self.links.pop() {
            self.inline.push_str(&end);
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock => self.flush(),
            TagEnd::Heading(level) => {
                let markup = std::mem::take(&mut self.inline);
                let mut parts = pieces(&markup);
                if parts.is_empty() {
                    parts.push(markup);
                }
                for part in parts {
                    let rtl = is_rtl(&words(&part));
                    self.push(Kind::Heading(level as u8, part), rtl);
                }
            }
            TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item => self.close(),
            TagEnd::CodeBlock => {
                if let Some((language, mut text)) = self.code.take() {
                    if text.ends_with('\n') {
                        text.pop();
                    }
                    let text = text.replace('\0', "");
                    self.push(Kind::Code { language, text }, false);
                }
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.inline);
                self.row.push(cell);
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                let row = std::mem::take(&mut self.row);
                if let Some((_, rows)) = &mut self.table {
                    push_row(rows, row);
                }
            }
            TagEnd::Table => {
                if let Some((aligns, rows)) = self.table.take() {
                    let rtl = rows.first().is_some_and(|r| is_rtl(&words(&r.join(" "))));
                    self.push(Kind::Table { aligns, rows }, rtl);
                }
            }
            TagEnd::Emphasis => self.inline.push_str("</i>"),
            TagEnd::Strong => self.inline.push_str("</b>"),
            TagEnd::Strikethrough => self.inline.push_str("</s>"),
            TagEnd::Link => self.link_end(),
            TagEnd::Image => {
                if self.pictures.pop() == Some(self.inline.len()) {
                    self.inline.push_str("picture");
                }
                self.link_end();
            }
            _ => {}
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => match &mut self.code {
                Some((_, code)) => code.push_str(&text),
                None => self.inline.push_str(&clean(&text)),
            },
            Event::Code(text) => {
                // Grey behind it reads in light and in dark.
                self.inline.push_str(&format!(
                    "<span background=\"#808080\" background_alpha=\"11%\" size=\"92%\"><tt>{}</tt></span>",
                    clean(&text)
                ));
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                let raw = html.trim_end_matches('\n');
                let start = raw.get(..3).unwrap_or(raw).to_ascii_lowercase();
                if start == "<br" {
                    self.inline.push('\n');
                } else if !(raw.starts_with("<!--") && raw.ends_with("-->")) {
                    self.inline.push_str(&clean(&html));
                }
            }
            Event::SoftBreak | Event::HardBreak => self.inline.push('\n'),
            Event::Rule => {
                self.flush();
                self.push(Kind::Rule, false);
            }
            Event::TaskListMarker(done) => {
                // Also in a loose list, where a paragraph is open by now.
                if let Some(Frame::Item(marker, _)) = self.stack.last_mut() {
                    *marker = Marker::Task(done);
                }
            }
            _ => {}
        }
    }
}

fn take_callout(blocks: &mut Vec<Block>) -> Option<Callout> {
    let Some(Block {
        kind: Kind::Text(markup),
        ..
    }) = blocks.first()
    else {
        return None;
    };
    let (word, rest) = markup.strip_prefix("<b>")?.split_once("</b>")?;
    let callout = match word.trim_end_matches(':').to_ascii_lowercase().as_str() {
        "info" => Callout::Info,
        "note" => Callout::Note,
        "warning" => Callout::Warning,
        "success" => Callout::Success,
        "error" => Callout::Error,
        _ => return None,
    };
    let rest = rest
        .trim_start_matches(|c: char| c == ':' || c.is_whitespace())
        .to_string();
    if rest.is_empty() {
        blocks.remove(0);
    } else {
        blocks[0] = Block {
            rtl: is_rtl(&words(&rest)),
            kind: Kind::Text(rest),
        };
    }
    Some(callout)
}

pub fn blocks(text: &str) -> Vec<Block> {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut builder = Builder {
        stack: vec![Frame::Root(Vec::new())],
        framed: Vec::new(),
        inline: String::new(),
        code: None,
        table: None,
        row: Vec::new(),
        links: Vec::new(),
        in_link: 0,
        pictures: Vec::new(),
        count: 0,
    };
    let mut rest = None;
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        let new_block = matches!(
            event,
            Event::Start(
                Tag::Paragraph
                    | Tag::Heading { .. }
                    | Tag::CodeBlock(_)
                    | Tag::Item
                    | Tag::BlockQuote(_)
                    | Tag::List(_)
                    | Tag::Table(_)
            )
        );
        if new_block && builder.count >= MAX_BLOCKS {
            rest = Some(&text[range.start..]);
            break;
        }
        builder.event(event);
    }
    builder.flush();
    while builder.stack.len() > 1 {
        builder.close_frame();
    }
    if let Some(rest) = rest {
        for piece in pieces(&clean(rest)) {
            let rtl = is_rtl(&words(&piece));
            builder.push(Kind::Text(piece), rtl);
        }
    }
    match builder.stack.pop() {
        Some(Frame::Root(blocks)) => blocks,
        _ => Vec::new(),
    }
}

fn first_line(blocks: &[Block], headings: bool) -> Option<String> {
    blocks.iter().find_map(|block| {
        let found = match &block.kind {
            Kind::Text(markup) => words(markup),
            Kind::Heading(_, markup) if headings => words(markup),
            Kind::Code { text, .. } => text.clone(),
            Kind::Quote(_, inner) => first_line(inner, headings)?,
            Kind::List(items) => items
                .iter()
                .find_map(|item| first_line(&item.blocks, headings))?,
            Kind::Table { rows, .. } => words(&rows.first()?.join(" ")),
            _ => return None,
        };
        let line = found.split_whitespace().collect::<Vec<_>>().join(" ");
        (!line.is_empty()).then_some(line)
    })
}

/// One line of words for a list row: no Markdown signs, and no heading when there is other text.
pub fn preview(text: &str) -> String {
    // The start is enough for one line.
    let start: String = text.chars().take(800).collect();
    let found = blocks(&start);
    first_line(&found, false)
        .or_else(|| first_line(&found, true))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(block: &Block) -> &str {
        match &block.kind {
            Kind::Text(t) | Kind::Heading(_, t) => t,
            other => panic!("not text: {other:?}"),
        }
    }

    #[test]
    fn a_ticket_keeps_its_headings_lists_table_code_and_panel() {
        let found = blocks(
            "## Plan\n\n1. first\n2. second\n   - inner\n\n- [x] done\n- [ ] open\n\n\
             | Size | Wait |\n| :-- | --: |\n| big | `1 s` |\n\n\
             ```rust\nlet a = \"<b>\";\n```\n\n> **Warning**\n>\n> Careful.\n\n---\nline one\nline two",
        );
        assert_eq!(found[0].kind, Kind::Heading(2, "Plan".into()));
        let Kind::List(numbered) = &found[1].kind else {
            panic!("{found:?}")
        };
        assert_eq!(numbered[1].marker, Marker::Number(2));
        assert_eq!(text(&numbered[1].blocks[0]), "second");
        let Kind::List(inner) = &numbered[1].blocks[1].kind else {
            panic!("the bullets are inside the second item")
        };
        assert_eq!(inner[0].marker, Marker::Bullet);
        let Kind::List(tasks) = &found[2].kind else {
            panic!("{found:?}")
        };
        assert_eq!(
            [tasks[0].marker, tasks[1].marker],
            [Marker::Task(true), Marker::Task(false)]
        );
        let Kind::Table { aligns, rows } = &found[3].kind else {
            panic!("{found:?}")
        };
        assert_eq!(aligns, &[Align::Start, Align::End]);
        assert_eq!(rows[0], ["Size", "Wait"]);
        assert!(rows[1][1].contains("<tt>1 s</tt>"), "{}", rows[1][1]);
        assert_eq!(
            found[4].kind,
            Kind::Code {
                language: "rust".into(),
                text: "let a = \"<b>\";".into()
            }
        );
        let Kind::Quote(Some(Callout::Warning), quoted) = &found[5].kind else {
            panic!("{found:?}")
        };
        assert_eq!(text(&quoted[0]), "Careful.");
        assert_eq!(found[6].kind, Kind::Rule);
        assert_eq!(text(&found[7]), "line one\nline two");
    }

    #[test]
    fn outside_text_is_escaped_and_only_safe_links_open() {
        let all: String = blocks(
            "<img src=x> **<i>** [a](javascript:alert(1)) [m](mailto:dev@example.com) \
             ![chart](https://x.test/p.png?a=1&b=2) [q](https://x.test/\"onclick) ~~old~~ <!-- hidden -->",
        )
        .iter()
        .map(|b| text(b).to_string())
        .collect();
        assert!(!all.contains("<img"), "{all}");
        assert!(all.contains("&lt;img src=x&gt;"), "{all}");
        assert!(all.contains("<b>&lt;i&gt;</b>"), "{all}");
        assert!(!all.contains("href=\"javascript"), "{all}");
        assert!(
            all.contains("<a href=\"mailto:dev@example.com\">m</a>"),
            "{all}"
        );
        assert!(
            all.contains("<a href=\"https://x.test/p.png?a=1&amp;b=2\">chart</a>"),
            "a picture is a link with its name, never loaded: {all}"
        );
        assert!(!all.contains("\"onclick"), "{all}");
        assert!(all.contains("<s>old</s>"), "{all}");
        assert!(!all.contains("hidden"), "{all}");
    }

    #[test]
    fn each_paragraph_has_its_own_direction() {
        let found = blocks("English first.\n\n**יש** לבדוק את זה.\n\n- שלום\n\n123 then words");
        let rtl: Vec<bool> = found.iter().map(|b| b.rtl).collect();
        assert_eq!(rtl, [false, true, true, false]);
    }

    #[test]
    fn a_list_row_preview_has_no_markdown_signs() {
        assert_eq!(
            preview("## Problem\n\nUploads **over** `100 MB` & [more](https://x.test)\nfail."),
            "Uploads over 100 MB & more fail."
        );
        assert_eq!(preview("# Only a heading"), "Only a heading");
        assert_eq!(preview("> - [x] quoted task"), "quoted task");
        assert_eq!(preview(""), "");
    }

    #[test]
    fn a_huge_or_hostile_text_stays_quick_and_bounded() {
        fn depth(blocks: &[Block]) -> usize {
            blocks
                .iter()
                .map(|b| match &b.kind {
                    Kind::Quote(_, inner) => 1 + depth(inner),
                    Kind::List(items) => {
                        1 + items.iter().map(|i| depth(&i.blocks)).max().unwrap_or(0)
                    }
                    _ => 0,
                })
                .max()
                .unwrap_or(0)
        }
        let started = std::time::Instant::now();
        let deep = blocks(&format!("{}deep", "> ".repeat(20_000)));
        assert!(depth(&deep) <= 8);
        let long = "Paragraph with **bold** and `code`.\n\n".repeat(12_000);
        let found = blocks(&long);
        assert!(found.len() <= 10_200, "{}", found.len());
        assert!(
            text(found.last().unwrap()).contains("Paragraph with **bold**"),
            "the rest is there as plain text"
        );
        let table = blocks(&format!("|a|\n|-|\n{}", "|b|\n".repeat(5_000)));
        let Kind::Table { rows, .. } = &table[0].kind else {
            panic!("{table:?}")
        };
        assert_eq!(
            rows.len(),
            5_001,
            "every row is there: the page shows them in parts"
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(4));
    }

    /// Outside text runs on the GTK thread: nothing in it may overflow the stack or take for ever.
    #[test]
    fn nesting_that_never_ends_is_cut_and_read_on_a_small_stack() {
        let small = std::thread::Builder::new().stack_size(256 * 1024);
        let read = small.spawn(|| {
            for text in [
                ">".repeat(30_000),
                "> ".repeat(30_000),
                "- ".repeat(30_000),
                "1. ".repeat(30_000),
                "> - ".repeat(15_000),
                format!("{}x{}", "*_".repeat(15_000), "_*".repeat(15_000)),
                format!("{}x{}", "[".repeat(30_000), "](u)".repeat(30_000)),
            ] {
                let found = blocks(&text);
                assert!(open_tags(&found) <= 20, "{}", &text[..8]);
                preview(&text);
                super::super::to_pango(&text);
            }
        });
        read.unwrap().join().unwrap();
    }

    /// The most markup tags open at once in any text.
    fn open_tags(blocks: &[Block]) -> usize {
        let of = |markup: &str| {
            let (mut open, mut most) = (0usize, 0);
            for tag in markup.split('<').skip(1) {
                match tag.starts_with('/') {
                    true => open = open.saturating_sub(1),
                    false => open += 1,
                }
                most = most.max(open);
            }
            most
        };
        blocks
            .iter()
            .map(|b| match &b.kind {
                Kind::Text(m) | Kind::Heading(_, m) => of(m),
                Kind::Quote(_, inner) => open_tags(inner),
                Kind::List(items) => items
                    .iter()
                    .map(|i| open_tags(&i.blocks))
                    .max()
                    .unwrap_or(0),
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn a_preview_takes_no_longer_however_deep_the_text_nests() {
        let started = std::time::Instant::now();
        for deep in [60, 30_000] {
            for marker in [">", "> ", "- ", "1. "] {
                preview(&format!("{}deep", marker.repeat(deep)));
            }
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn comments_that_never_close_take_linear_time() {
        let started = std::time::Instant::now();
        for text in [
            "<!--",
            "a <!-- ",
            "<!--\n",
            "- <!--\n",
            "<![CDATA[",
            "<?",
            "<a ",
        ] {
            let text = text.repeat(100_000);
            blocks(&text);
            preview(&text);
            super::super::to_pango(&text[..100_000.min(text.len())]);
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn dense_text_comes_in_pieces_that_can_be_shown_one_part_at_a_time() {
        let dense = "word **bold** ".repeat(80_000);
        for text in [dense.clone(), "Short.\n\n".repeat(2_000) + &dense] {
            let found = blocks(&text);
            let markups: Vec<&String> = found
                .iter()
                .filter_map(|b| match &b.kind {
                    Kind::Text(m) => Some(m),
                    _ => None,
                })
                .collect();
            assert!(
                markups.iter().all(|m| m.len() <= 2 * PIECE),
                "too long for one label"
            );
            let words: usize = markups.iter().map(|m| m.matches("bold").count()).sum();
            assert_eq!(words, 80_000, "nothing is dropped");
        }
    }

    #[test]
    fn long_headings_and_cells_are_cut_like_paragraphs() {
        let long = "word ".repeat(20_000);
        let found = blocks(&format!("# {long}\n\n|a|b|\n|-|-|\n|{long}|x|\n"));
        let mut words_shown = 0;
        for block in &found {
            let markups: Vec<&String> = match &block.kind {
                Kind::Heading(_, m) => vec![m],
                Kind::Table { rows, .. } => rows.iter().flatten().collect(),
                _ => vec![],
            };
            for m in markups {
                assert!(m.len() <= 2 * PIECE, "{}", m.len());
                words_shown += m.matches("word").count();
            }
        }
        assert_eq!(words_shown, 40_000, "nothing is dropped");
    }
}
