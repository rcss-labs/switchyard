//! Search old work (`search.*`, docs/api.md "Search old work"): what was asked, what is shown, and
//! which answer still counts. No GTK and no I/O.

use crate::markdown::escape;
use chrono::{DateTime, Utc};
use switchyard_proto::*;

/// Messages in one page of a conversation.
pub const PAGE: u32 = 100;
/// Bytes of a message that one row draws.
pub const PART: usize = 4000;

pub fn supported(capabilities: &[String]) -> bool {
    capabilities.iter().any(|c| c == CAPABILITY_SEARCH)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Period {
    #[default]
    Any,
    Week,
    Month,
    Year,
}

impl Period {
    pub const ALL: [Period; 4] = [Period::Any, Period::Week, Period::Month, Period::Year];

    pub fn label(self) -> &'static str {
        match self {
            Period::Any => "Any time",
            Period::Week => "Past week",
            Period::Month => "Past month",
            Period::Year => "Past year",
        }
    }

    pub fn since(self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let days = match self {
            Period::Any => return None,
            Period::Week => 7,
            Period::Month => 31,
            Period::Year => 365,
        };
        Some(now - chrono::Duration::days(days))
    }
}

/// What a step to another match needs.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// The message is in the page that is shown.
    Here(u32),
    /// Its page has to be read.
    Read { ticket: u64, around: u32 },
}

/// One row of a conversation.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Earlier,
    /// A message, or a part of a long one.
    Part {
        n: u32,
        kind: MessageKind,
        at: Option<DateTime<Utc>>,
        spans: Vec<TextSpan>,
        first: bool,
        last: bool,
        cut: bool,
    },
    Later,
}

#[derive(Default)]
pub struct Search {
    pub words: String,
    pub project: Option<String>,
    pub agent: Option<AgentKind>,
    pub host: Option<String>,
    pub period: Period,
    pub in_output: bool,
    /// What did not work.
    pub problem: Option<String>,
    /// Counts the questions; only the answer to the newest counts.
    asked: u64,
    results: Option<SearchResults>,
    /// The question that `results` answers.
    results_for: u64,
    searching: bool,
    conversation: Option<ConversationView>,
    /// Counts what was asked of the reader; only the newest may replace the page.
    opened: u64,
    /// Counts the pages shown, so that "Earlier" of a replaced one is dropped.
    page: u64,
    /// The match the owner chose, and the one that is on screen, as places in `matches`.
    chosen: Option<usize>,
    shown: Option<usize>,
    /// The index is being filled for the first time, or again after "Delete the index".
    filling: bool,
    /// The index was deleted, and Core has not been seen to read since.
    emptied: bool,
    status_seen: bool,
    /// The agents that conversations were continued in here; an answer asked before knows none.
    continued: std::collections::HashMap<String, String>,
    /// The agents there were at the last look.
    agents: std::collections::BTreeSet<String>,
}

impl Search {
    /// Words or a filter changed. The question to ask after the typing pause, if there is one.
    pub fn changed(&mut self) -> Option<u64> {
        self.asked += 1;
        // What is still on its way is for other words.
        self.searching = false;
        self.problem = None;
        // A conversation that is still on its way must not open over what is typed now.
        self.opened += 1;
        if self.words.trim().is_empty() {
            self.results = None;
            return None;
        }
        Some(self.asked)
    }

    pub fn query(&self, now: DateTime<Utc>) -> SearchQuery {
        SearchQuery {
            words: self.words.trim().to_string(),
            project: self.project.clone(),
            agent: self.agent,
            host: self.host.clone(),
            since: self.period.since(now),
            in_output: self.in_output,
            ..SearchQuery::default()
        }
    }

    /// The pause is over. False when something newer was asked.
    pub fn start(&mut self, ticket: u64) -> bool {
        let newest = ticket == self.asked;
        self.searching |= newest;
        newest
    }

    pub fn answered(&mut self, ticket: u64, offset: u32, answer: Result<SearchResults, String>) {
        if ticket != self.asked {
            return;
        }
        self.searching = false;
        match answer {
            Ok(mut found) => {
                if let Some(shown) = self.results.take().filter(|_| offset > 0) {
                    let mut hits = shown.hits;
                    let new: Vec<SearchHit> = found
                        .hits
                        .into_iter()
                        .filter(|hit| !hits.iter().any(|h| h.key == hit.key))
                        .collect();
                    hits.extend(new);
                    found.hits = hits;
                }
                for hit in &mut found.hits {
                    if let Some(session) = self.continued.get(&hit.key) {
                        hit.session_id.get_or_insert_with(|| session.clone());
                    }
                }
                self.results = Some(found);
                self.results_for = ticket;
            }
            Err(why) => self.problem = Some(why),
        }
    }

    /// "More results": the question and where to go on, unless other words are on their way.
    pub fn more(&mut self) -> Option<(u64, u32)> {
        let shown = self.results.as_ref().filter(|r| r.more)?;
        if self.searching || self.results_for != self.asked {
            return None;
        }
        let offset = shown.hits.len() as u32;
        self.searching = true;
        Some((self.asked, offset))
    }

    pub fn results(&self) -> Option<&SearchResults> {
        self.results.as_ref()
    }

    pub fn searching(&self) -> bool {
        self.searching
    }

    pub fn conversation(&self) -> Option<&ConversationView> {
        self.conversation.as_ref()
    }

    /// A conversation is about to be read.
    pub fn open(&mut self) -> u64 {
        self.opened += 1;
        self.problem = None;
        self.opened
    }

    /// The page arrived. The message to scroll to.
    pub fn read(&mut self, ticket: u64, view: ConversationView, around: u32) -> Option<u32> {
        if ticket != self.opened {
            return None;
        }
        let matches = &view.matches;
        let at = matches
            .iter()
            .position(|&n| n >= around)
            .or(matches.len().checked_sub(1));
        let to = at.map_or(around, |at| matches[at]);
        self.chosen = at;
        self.shown = at;
        self.page += 1;
        let mut view = view;
        if let Some(session) = self.continued.get(&view.key) {
            view.session_id.get_or_insert_with(|| session.clone());
        }
        self.conversation = Some(view);
        Some(to)
    }

    pub fn read_failed(&mut self, ticket: u64, message: String) {
        if ticket == self.opened {
            self.chosen = self.shown;
            self.problem = Some(message);
        }
    }

    /// "Match i of n".
    pub fn match_number(&self) -> Option<(usize, usize)> {
        let total = self.conversation.as_ref()?.matches.len();
        Some((self.chosen? + 1, total))
    }

    /// The message of the chosen match.
    pub fn current(&self) -> Option<u32> {
        self.conversation
            .as_ref()?
            .matches
            .get(self.chosen?)
            .copied()
    }

    /// The next (1) or previous (-1) match. The last one chosen wins.
    pub fn step(&mut self, by: isize) -> Option<Step> {
        let view = self.conversation.as_ref()?;
        let to = self.chosen?.checked_add_signed(by)?;
        let n = *view.matches.get(to)?;
        let here = view.messages.iter().any(|m| m.n == n);
        self.chosen = Some(to);
        // What is still being read is for a match that was passed.
        self.opened += 1;
        if here {
            self.shown = Some(to);
            return Some(Step::Here(n));
        }
        Some(Step::Read {
            ticket: self.opened,
            around: n,
        })
    }

    /// What `search.conversation` is asked.
    pub fn page_of(&self, key: &str, around: Option<u32>, from: Option<u32>) -> SearchConversation {
        SearchConversation {
            key: key.into(),
            words: self.words.trim().into(),
            in_output: self.in_output,
            around,
            from,
            count: Some(PAGE),
        }
    }

    /// "Earlier" or "Later".
    pub fn more_of_it(&self, earlier: bool) -> Option<(u64, SearchConversation)> {
        let view = self.conversation.as_ref()?;
        // Around the first message: `from` counts hidden messages too, and could give nothing new.
        let (around, from) = if earlier {
            (Some(view.messages.first()?.n), None)
        } else {
            (None, Some(view.messages.last()?.n + 1))
        };
        Some((self.page, self.page_of(&view.key, around, from)))
    }

    pub fn add(&mut self, page: u64, more: ConversationView, earlier: bool) {
        let current = self.current();
        let Some(view) = self.conversation.as_mut().filter(|_| page == self.page) else {
            return;
        };
        let (Some(first), Some(last)) = (
            view.messages.first().map(|m| m.n),
            view.messages.last().map(|m| m.n),
        ) else {
            return;
        };
        if earlier {
            let mut messages: Vec<ConversationMessage> = more.messages;
            messages.retain(|m| m.n < first);
            messages.append(&mut view.messages);
            view.messages = messages;
            view.earlier = more.earlier;
        } else {
            view.messages
                .extend(more.messages.into_iter().filter(|m| m.n > last));
            view.later = more.later;
        }
        view.matches = more.matches;
        // The same message stays the current one.
        let at = current.and_then(|n| view.matches.iter().position(|&m| m == n));
        self.chosen = at.or(self.chosen);
        self.shown = self.chosen;
    }

    /// Back to the results.
    pub fn close(&mut self) {
        self.opened += 1;
        self.page += 1;
        self.conversation = None;
        self.chosen = None;
        self.shown = None;
        self.problem = None;
    }

    /// The agents there are now. True when one that was removed is no longer offered to be opened.
    pub fn agents(&mut self, present: std::collections::BTreeSet<String>) -> bool {
        let gone = |id: &String| self.agents.contains(id) && !present.contains(id);
        let mut changed = false;
        let hits = self.results.iter_mut().flat_map(|r| &mut r.hits);
        let view = self.conversation.as_mut().map(|v| &mut v.session_id);
        for session in hits.map(|h| &mut h.session_id).chain(view) {
            if session.as_ref().is_some_and(&gone) {
                *session = None;
                changed = true;
            }
        }
        self.continued.retain(|_, id| !gone(id));
        self.agents = present;
        changed
    }

    /// An agent goes on with the conversation now.
    pub fn continued(&mut self, key: &str, session: &str) {
        self.continued.insert(key.into(), session.into());
        for hit in self.results.iter_mut().flat_map(|r| &mut r.hits) {
            if hit.key == key {
                hit.session_id = Some(session.into());
            }
        }
        if let Some(view) = self.conversation.as_mut().filter(|v| v.key == key) {
            view.session_id = Some(session.into());
        }
    }

    /// The index is deleted and built again.
    pub fn rebuilding(&mut self) {
        self.filling = true;
        self.emptied = true;
    }

    /// Core told how the index is doing. True when the search has to be made again: after the
    /// first fill or a rebuild, and only while the list is what is shown.
    pub fn index(&mut self, status: &SearchStatus, list_shown: bool) -> bool {
        if !std::mem::replace(&mut self.status_seen, true) && status.indexing {
            self.filling = true;
        }
        if status.indexing {
            self.emptied = false;
            return false;
        }
        // It answers a rebuild before it reads: until then, an empty index is not a filled one.
        if self.emptied && status.conversations == 0 {
            return false;
        }
        self.emptied = false;
        std::mem::take(&mut self.filling) && list_shown && !self.words.trim().is_empty()
    }
}

/// The text of a message in parts of at most `max` bytes, cut at line ends where there are any. A
/// searched word well into a part starts its own, so that the row with it shows it.
pub fn parts(spans: &[TextSpan], max: usize) -> Vec<Vec<TextSpan>> {
    /// The most that may lie above a searched word in its row.
    const ABOVE: usize = 600;
    // Whole lines first: a line may be made of several pieces.
    let mut lines: Vec<Vec<(&str, bool)>> = vec![vec![]];
    for span in spans {
        for piece in span.text.split_inclusive('\n') {
            lines
                .last_mut()
                .expect("one at least")
                .push((piece, span.mark));
            if piece.ends_with('\n') {
                lines.push(vec![]);
            }
        }
    }
    let mut parts = vec![];
    let mut part: Vec<TextSpan> = vec![];
    let (mut size, mut marked) = (0, false);
    for line in lines {
        let length: usize = line.iter().map(|p| p.0.len()).sum();
        let found = line.iter().any(|p| p.1);
        let too_long = size + length > max;
        if size > 0 && (too_long || (found && !marked && size > ABOVE)) {
            parts.push(std::mem::take(&mut part));
            (size, marked) = (0, false);
        }
        marked |= found;
        for (mut text, mark) in line {
            while !text.is_empty() {
                // A line longer than a part is cut where a character ends.
                let room = max - size;
                let fits = if text.len() <= room {
                    text.len()
                } else {
                    (0..=room)
                        .rev()
                        .find(|&i| text.is_char_boundary(i))
                        .unwrap_or(0)
                };
                if fits == 0 {
                    parts.push(std::mem::take(&mut part));
                    size = 0;
                    continue;
                }
                match part.last_mut().filter(|last| last.mark == mark) {
                    Some(last) => last.text.push_str(&text[..fits]),
                    None => part.push(TextSpan {
                        text: text[..fits].into(),
                        mark,
                    }),
                }
                size += fits;
                text = &text[fits..];
            }
        }
    }
    if !part.is_empty() || parts.is_empty() {
        parts.push(part);
    }
    parts
}

pub fn rows(view: &ConversationView) -> Vec<Row> {
    let mut rows = vec![];
    if view.earlier {
        rows.push(Row::Earlier);
    }
    for message in &view.messages {
        let parts = parts(&message.text, PART);
        let count = parts.len();
        for (at, spans) in parts.into_iter().enumerate() {
            rows.push(Row::Part {
                n: message.n,
                kind: message.kind,
                at: message.at,
                spans,
                first: at == 0,
                last: at + 1 == count,
                cut: message.cut,
            });
        }
    }
    if view.later {
        rows.push(Row::Later);
    }
    rows
}

/// The row to bring into view for message `n`: the first of its parts with a searched word.
pub fn row_of(rows: &[Row], n: u32) -> Option<usize> {
    let of = |row: &Row| matches!(row, Row::Part { n: m, .. } if *m == n);
    let marked = |row: &Row| matches!(row, Row::Part { spans, .. } if spans.iter().any(|s| s.mark));
    rows.iter()
        .position(|r| of(r) && marked(r))
        .or_else(|| rows.iter().position(of))
}

/// A line of at most `max` characters, with its first searched word in it.
pub fn one_line(spans: &[TextSpan], max: usize) -> Vec<TextSpan> {
    let chars = |s: &TextSpan| s.text.chars().count();
    let found: usize = spans.iter().take_while(|s| !s.mark).map(chars).sum();
    // Some words before it stay.
    let has_mark = spans.iter().any(|s| s.mark);
    let mut skip = if has_mark && found > max / 2 {
        found - max / 4
    } else {
        0
    };
    let mut head = skip > 0;
    let mut left = max;
    let mut line: Vec<TextSpan> = vec![];
    for span in spans {
        let length = chars(span);
        if skip >= length {
            skip -= length;
            continue;
        }
        let mut text: String = span.text.chars().skip(skip).take(left).collect();
        let cut = length - skip > left;
        left -= text.chars().count();
        skip = 0;
        if std::mem::take(&mut head) {
            text.insert(0, '…');
        }
        if cut {
            text.push('…');
        }
        line.push(TextSpan {
            text,
            mark: span.mark,
        });
        if cut || left == 0 {
            break;
        }
    }
    line
}

/// Pango markup of outside text with the searched words marked.
pub fn markup(spans: &[TextSpan]) -> String {
    spans
        .iter()
        .map(|span| {
            // A NUL would end the text for GTK.
            let text = escape(&span.text.replace('\0', ""));
            if span.mark {
                format!("<span background=\"#F57400\" bgalpha=\"35%\"><b>{text}</b></span>")
            } else {
                text
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(text: &str, mark: bool) -> TextSpan {
        TextSpan {
            text: text.into(),
            mark,
        }
    }

    fn hit(key: &str) -> SearchHit {
        SearchHit {
            key: key.into(),
            agent: AgentKind::Claude,
            host: "local".into(),
            title: key.into(),
            project: "shop".into(),
            folder: "/tmp/shop".into(),
            at: Utc::now(),
            message: 0,
            lines: vec![],
            gone: false,
            folder_exists: true,
            session_id: None,
        }
    }

    fn found(keys: &[&str], more: bool) -> SearchResults {
        SearchResults {
            hits: keys.iter().map(|k| hit(k)).collect(),
            more,
            not_searched: vec![],
            status: SearchStatus::default(),
        }
    }

    fn keys(search: &Search) -> Vec<&str> {
        search
            .results()
            .map(|r| r.hits.iter().map(|h| h.key.as_str()).collect())
            .unwrap_or_default()
    }

    fn view(from: u32, to: u32, matches: &[u32]) -> ConversationView {
        ConversationView {
            key: "k".into(),
            title: "t".into(),
            project: "p".into(),
            folder: "/tmp".into(),
            agent: AgentKind::Claude,
            gone: false,
            folder_exists: true,
            session_id: None,
            matches: matches.to_vec(),
            messages: (from..to)
                .map(|n| ConversationMessage {
                    n,
                    kind: MessageKind::Agent,
                    at: None,
                    text: vec![span("word", matches.contains(&n))],
                    cut: false,
                })
                .collect(),
            earlier: from > 0,
            later: true,
        }
    }

    fn typed(words: &str) -> (Search, u64) {
        let mut search = Search {
            words: words.into(),
            ..Search::default()
        };
        let ticket = search.changed().expect("a question");
        (search, ticket)
    }

    #[test]
    fn a_late_answer_never_replaces_a_newer_one_and_blank_words_show_nothing() {
        let (mut search, old) = typed("part");
        assert!(search.start(old));
        search.words = "parts".into();
        let new = search.changed().unwrap();
        assert!(!search.start(old));
        assert!(search.start(new) && search.searching());
        search.answered(new, 0, Ok(found(&["new"], false)));
        search.answered(old, 0, Ok(found(&["old"], false)));
        assert_eq!(keys(&search), ["new"]);
        assert!(!search.searching());
        search.words = "  ".into();
        assert_eq!(search.changed(), None);
        assert!(search.results().is_none());
    }

    #[test]
    fn more_results_are_added_once_and_not_while_other_words_wait() {
        let (mut search, ticket) = typed("a");
        search.start(ticket);
        search.answered(ticket, 0, Ok(found(&["1", "2"], true)));
        assert_eq!(search.more(), Some((ticket, 2)));
        assert_eq!(search.more(), None, "on its way already");
        search.answered(ticket, 2, Ok(found(&["2", "3"], true)));
        assert_eq!(keys(&search), ["1", "2", "3"]);
        search.words = "ab".into();
        search.changed();
        assert_eq!(search.more(), None, "the shown hits are of other words");
    }

    #[test]
    fn the_query_has_the_words_and_the_filters() {
        let (mut search, _) = typed("  two words ");
        search.project = Some("shop".into());
        search.period = Period::Week;
        search.in_output = true;
        let now = Utc::now();
        let query = search.query(now);
        assert_eq!(query.words, "two words");
        assert_eq!(query.project.as_deref(), Some("shop"));
        assert_eq!(query.since, Some(now - chrono::Duration::days(7)));
        assert!(query.in_output);
    }

    #[test]
    fn it_searches_again_once_after_the_first_fill_or_a_rebuild_and_only_where_it_shows() {
        let status = |indexing| SearchStatus {
            indexing,
            ..SearchStatus::default()
        };
        let (mut search, _) = typed("a");
        assert!(!search.index(&status(true), true));
        assert!(search.index(&status(false), true), "the first fill ended");
        assert!(!search.index(&status(false), true));
        // What changes later is read without the results being thrown away.
        assert!(!search.index(&status(true), true));
        assert!(!search.index(&status(false), true));
        search.rebuilding();
        // Core answers the rebuild before it reads: the empty index is not the end of it.
        assert!(!search.index(&status(false), true), "not begun");
        assert!(!search.index(&status(true), true));
        assert!(!search.index(&status(false), false), "not shown");
        assert!(!search.index(&status(false), true));
        // A fill that was over before Core said that it had begun.
        search.rebuilding();
        let filled = SearchStatus {
            conversations: 3,
            ..status(false)
        };
        assert!(search.index(&filled, true));
        assert!(!search.index(&filled, true));
    }

    #[test]
    fn the_last_chosen_match_wins_and_a_failed_read_goes_back() {
        let mut search = Search::default();
        let ticket = search.open();
        assert_eq!(search.read(ticket, view(0, 10, &[2, 5, 40]), 3), Some(5));
        assert_eq!(search.match_number(), Some((2, 3)));
        let Some(Step::Read {
            ticket: next,
            around: 40,
        }) = search.step(1)
        else {
            panic!("message 40 is on another page");
        };
        assert_eq!(search.match_number(), Some((3, 3)));
        assert_eq!(search.step(1), None);
        // Previous at once: the page of the Next match must not come after it.
        assert_eq!(search.step(-1), Some(Step::Here(5)));
        assert_eq!(search.read(next, view(30, 50, &[2, 5, 40]), 40), None);
        assert_eq!(search.match_number(), Some((2, 3)));
        let Some(Step::Read { ticket: next, .. }) = search.step(1) else {
            panic!("another page");
        };
        search.read_failed(next, "no".into());
        assert_eq!(search.match_number(), Some((2, 3)));
        assert_eq!(search.current(), Some(5));
        assert_eq!(search.problem.as_deref(), Some("no"));
        // The page arrives after "Results": nothing opens again.
        let Some(Step::Read { ticket: next, .. }) = search.step(1) else {
            panic!("another page");
        };
        search.close();
        assert_eq!(search.read(next, view(30, 50, &[2, 5, 40]), 40), None);
        assert!(search.conversation().is_none());
    }

    #[test]
    fn earlier_and_later_add_to_the_page_that_asked() {
        let mut search = Search::default();
        let ticket = search.open();
        search.read(ticket, view(10, 20, &[12]), 12);
        let (page, asked) = search.more_of_it(true).unwrap();
        assert_eq!(
            (asked.around, asked.from, asked.count),
            (Some(10), None, Some(PAGE))
        );
        search.add(page, view(5, 15, &[12]), true);
        let shown: Vec<u32> = search
            .conversation()
            .unwrap()
            .messages
            .iter()
            .map(|m| m.n)
            .collect();
        assert_eq!(shown, (5..20).collect::<Vec<_>>());
        let (page, asked) = search.more_of_it(false).unwrap();
        assert_eq!((asked.around, asked.from), (None, Some(20)));
        let ticket = search.open();
        search.read(ticket, view(40, 50, &[41]), 41);
        search.add(page, view(20, 30, &[]), false);
        assert_eq!(
            search.conversation().unwrap().messages.len(),
            10,
            "another page now"
        );
    }

    #[test]
    fn a_message_of_a_megabyte_is_in_parts_and_the_match_is_the_row() {
        let line = "a line of a log that goes on and on\n";
        let long = line.repeat(30_000);
        let spans = vec![
            span(&long, false),
            span("needle", true),
            span(&"é".repeat(9000), false),
        ];
        let parts = parts(&spans, PART);
        assert!(parts.len() > 200);
        for part in &parts {
            assert!(part.iter().map(|s| s.text.len()).sum::<usize>() <= PART);
        }
        let joined: String = parts.iter().flatten().map(|s| s.text.as_str()).collect();
        assert_eq!(
            joined,
            spans.iter().map(|s| s.text.as_str()).collect::<String>()
        );
        assert!(
            parts[0].last().unwrap().text.ends_with('\n'),
            "cut at a line end"
        );

        let mut shown = view(3, 5, &[4]);
        shown.messages[1].text = spans;
        let rows = rows(&shown);
        assert_eq!(rows[0], Row::Earlier);
        assert_eq!(rows.last(), Some(&Row::Later));
        let at = row_of(&rows, 4).unwrap();
        let Row::Part { spans, first, .. } = &rows[at] else {
            panic!("a part");
        };
        assert!(!first && spans.iter().any(|s| s.mark));
        assert_eq!(row_of(&rows, 3), Some(1));
        // So near the top of its row that bringing the row into view shows it.
        let before: usize = spans
            .iter()
            .take_while(|s| !s.mark)
            .map(|s| s.text.len())
            .sum();
        assert!(before < 1000, "{before}");
    }

    #[test]
    fn outside_text_is_no_markup() {
        let marked = markup(&[span("<b>&\0 ", false), span("<i>", true)]);
        assert!(marked.starts_with("&lt;b&gt;&amp; <span"), "{marked}");
        assert!(marked.contains("<b>&lt;i&gt;</b></span>"), "{marked}");
        assert!(!marked.contains('\0'));
    }

    #[test]
    fn typing_on_drops_a_conversation_that_is_still_read() {
        let mut search = Search::default();
        let ticket = search.open();
        search.words = "more".into();
        search.changed();
        assert_eq!(search.read(ticket, view(0, 3, &[1]), 1), None);
        assert!(search.conversation().is_none());
    }

    #[test]
    fn an_older_answer_does_not_forget_the_agent_that_has_it_now() {
        let (mut search, ticket) = typed("a");
        search.start(ticket);
        search.continued("1", "agent-7");
        search.answered(ticket, 0, Ok(found(&["1"], false)));
        assert_eq!(
            search.results().unwrap().hits[0].session_id.as_deref(),
            Some("agent-7")
        );
        let ticket = search.open();
        search.read(
            ticket,
            ConversationView {
                key: "1".into(),
                ..view(0, 3, &[1])
            },
            1,
        );
        assert_eq!(
            search.conversation().unwrap().session_id.as_deref(),
            Some("agent-7")
        );
    }

    #[test]
    fn a_very_long_line_of_a_hit_is_cut_around_the_word() {
        let spans = [
            span(&"x".repeat(100_000), false),
            span("needle", true),
            span(&"y".repeat(100_000), false),
        ];
        let line = one_line(&spans, 400);
        let text: String = line.iter().map(|s| s.text.as_str()).collect();
        assert!(
            text.chars().count() <= 402 && text.starts_with('…'),
            "{}",
            text.len()
        );
        assert!(line.iter().any(|s| s.mark && s.text == "needle"));
    }

    #[test]
    fn a_status_answer_older_than_an_event_keeps_only_its_projects() {
        let mut state = crate::state::AppState::default();
        let asked = state.search_version();
        state.apply_event(switchyard_proto::Event::SearchIndexChanged(
            SearchStatus::default(),
        ));
        let old = SearchStatus {
            indexing: true,
            projects: vec!["shop".into()],
            ..SearchStatus::default()
        };
        state.take_search_answer(old, asked);
        let shown = state.search_status.unwrap();
        assert!(!shown.indexing);
        assert_eq!(shown.projects, ["shop"]);
    }
}
