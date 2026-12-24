//! Words: how they are cut, compared and marked. The index, the query and the marking use the
//! same rules.

use switchyard_proto::TextSpan;

/// Hebrew writes "and", "the", "in", "to", "from", "that" and "as" as part of the next word.
const HEBREW_PREFIXES: [&str; 21] = [
    "ו", "ה", "ב", "ל", "מ", "ש", "כ", "וה", "וב", "ול", "ומ", "וש", "וכ", "שה", "שב", "של", "שמ",
    "מה", "כש", "ושה", "וכש",
];
/// Vowel points and cantillation marks. The maqaf (U+05BE) is a hyphen and stays.
fn is_hebrew_point(c: char) -> bool {
    matches!(
        c,
        '\u{0591}'
            ..='\u{05BD}'
                | '\u{05BF}'
                | '\u{05C1}'
                | '\u{05C2}'
                | '\u{05C4}'
                | '\u{05C5}'
                | '\u{05C7}'
    )
}

fn is_hebrew_letter(c: char) -> bool {
    matches!(c, '\u{05D0}'..='\u{05EA}')
}

/// The text as it is indexed: Hebrew without its points.
pub fn indexed(text: &str) -> String {
    text.chars().filter(|c| !is_hebrew_point(*c)).collect()
}

fn part_of_word(c: char) -> bool {
    c.is_alphanumeric() || is_hebrew_point(c)
}

fn folded(word: &str) -> String {
    indexed(word).to_lowercase()
}

/// One searched word and the forms it also matches as the start of a word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    forms: Vec<String>,
}

impl Term {
    fn new(word: String) -> Self {
        let mut forms = Vec::new();
        if word.chars().count() >= 2 && word.chars().all(is_hebrew_letter) {
            forms = HEBREW_PREFIXES
                .iter()
                .map(|prefix| format!("{prefix}{word}"))
                .collect();
        }
        forms.insert(0, word);
        Term { forms }
    }

    /// For `MATCH`: any form, at the start of a word. A form is only letters and digits.
    pub fn query(&self) -> String {
        let forms: Vec<String> = self.forms.iter().map(|f| format!("\"{f}\"*")).collect();
        forms.join(" OR ")
    }

    fn starts(&self, word: &str) -> bool {
        self.forms
            .iter()
            .any(|form| word.starts_with(form.as_str()))
    }
}

/// `text` as a panel may show it: without the colour and cursor sequences of a terminal, and
/// without control characters but line breaks and tabs.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // `ESC [ ... letter`; of another sequence only the escape goes.
            if chars.next_if_eq(&'[').is_some() {
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            continue;
        }
        if !c.is_control() || matches!(c, '\n' | '\t') {
            out.push(c);
        }
    }
    out
}

/// The words of a query, without doubles.
pub fn terms(query: &str) -> Vec<Term> {
    let mut words: Vec<String> = Vec::new();
    for word in query.split(|c| !part_of_word(c)) {
        let word = folded(word);
        if !word.is_empty() && !words.contains(&word) {
            words.push(word);
        }
    }
    words.into_iter().map(Term::new).collect()
}

/// Where the words of `text` that match are, as byte ranges.
fn matching(text: &str, terms: &[Term]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut start = None;
    let ends = std::iter::once((text.len(), ' '));
    for (at, c) in text.char_indices().chain(ends) {
        match (part_of_word(c), start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                let word = folded(&text[from..at]);
                if terms.iter().any(|t| t.starts(&word)) {
                    found.push((from, at));
                }
                start = None;
            }
            _ => {}
        }
    }
    found
}

/// `text` in pieces, the matching words marked.
pub fn spans(text: &str, terms: &[Term]) -> Vec<TextSpan> {
    let mut out = Vec::new();
    let mut done = 0;
    let mut push = |piece: &str, mark: bool| {
        if !piece.is_empty() {
            out.push(TextSpan {
                text: piece.to_string(),
                mark,
            });
        }
    };
    for (from, to) in matching(text, terms) {
        push(&text[done..from], false);
        push(&text[from..to], true);
        done = to;
    }
    push(&text[done..], false);
    out
}

/// Of a line, the part around its first match, at most about 160 characters.
fn window(line: &str, terms: &[Term]) -> String {
    const BEFORE: usize = 60;
    const LONGEST: usize = 160;
    let first = matching(line, terms).first().map_or(0, |m| m.0);
    let skipped = line[..first].chars().count().saturating_sub(BEFORE);
    let mut out = String::new();
    if skipped > 0 {
        out.push('…');
    }
    let mut chars = line.chars().skip(skipped);
    out.extend(chars.by_ref().take(LONGEST));
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

/// Two lines around the first match, or the first two when none is marked.
pub fn excerpt(text: &str, terms: &[Term]) -> Vec<Vec<TextSpan>> {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let hit = lines
        .iter()
        .position(|l| !matching(l, terms).is_empty())
        .unwrap_or(0);
    let from = if hit + 1 == lines.len() {
        hit.saturating_sub(1)
    } else {
        hit
    };
    lines
        .iter()
        .skip(from)
        .take(2)
        .map(|line| spans(&window(line.trim(), terms), terms))
        .collect()
}
