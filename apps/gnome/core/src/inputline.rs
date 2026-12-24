//! What the owner has typed into an agent's input line and not sent, as far as the app can know it:
//! from the keys that went to the terminal, checked against its screen. Text that the program puts
//! there itself is not seen, so after a key that moves in the line or edits it, the line may hold
//! anything until it is sent or cleared. No GTK.

#[derive(Debug, Default, Clone)]
pub struct InputLine {
    typed: String,
    /// A key was used after which the line is not known.
    unknown: bool,
    /// The app pasted the path of a file into the line.
    attached: bool,
}

impl InputLine {
    /// Bytes that the terminal sends to the program because of the owner.
    pub fn sent(&mut self, data: &str) {
        let mut rest = data.chars().peekable();
        let mut pasting = false;
        while let Some(c) = rest.next() {
            match c {
                '\x1b' => match rest.next() {
                    // A control sequence: a key, a report, or the marks around a paste.
                    Some('[') => {
                        let mut sequence = String::new();
                        for c in rest.by_ref() {
                            sequence.push(c);
                            if ('\x40'..='\x7e').contains(&c) {
                                break;
                            }
                        }
                        match sequence.as_str() {
                            "200~" => pasting = true,
                            "201~" => pasting = false,
                            // A mouse report of the old kind has three more bytes.
                            "M" => rest.by_ref().take(3).for_each(drop),
                            keys => self.unknown |= edits(keys),
                        }
                    }
                    Some('O') => {
                        let key = rest.next();
                        self.unknown |= key.is_some_and(|k| "ABCDFH".contains(k));
                    }
                    // A string that the terminal reports, up to BEL or ESC \.
                    Some(']' | 'P' | '_' | '^') => {
                        while let Some(c) = rest.next() {
                            if c == '\x07' || (c == '\x1b' && rest.next_if_eq(&'\\').is_some()) {
                                break;
                            }
                        }
                    }
                    // Alt+Enter: a new line of the same message.
                    Some('\r') => self.typed.push('\n'),
                    // Alt+Backspace.
                    Some('\x7f' | '\x08') => self.take_word(),
                    // Alt with a key moves in the line or changes it.
                    Some(_) => self.unknown = true,
                    None => {}
                },
                '\r' | '\n' if pasting => self.typed.push('\n'),
                // Ctrl+J, and a backslash before Return: a new line of the same message.
                '\n' => self.typed.push('\n'),
                '\r' if self.typed.ends_with('\\') => self.typed.push('\n'),
                '\r' | '\x03' | '\x15' => self.clear(),
                '\x7f' | '\x08' => {
                    self.typed.pop();
                }
                '\x17' => self.take_word(),
                // Ctrl+L and Ctrl+O only change what is shown.
                '\x0c' | '\x0f' => {}
                c if !c.is_control() => self.typed.push(c),
                // Tab completes, and Ctrl with a letter edits, searches or brings text back.
                _ => self.unknown = true,
            }
        }
    }

    /// The least that any program takes as a word: what it leaves is still counted.
    fn take_word(&mut self) {
        let end = self.typed.trim_end().len();
        self.typed.truncate(end);
        let letters = self.typed.ends_with(char::is_alphanumeric);
        while self
            .typed
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace() && c.is_alphanumeric() == letters)
        {
            self.typed.pop();
        }
    }

    /// The app pasted the path of a file: the program may show it in other words.
    pub fn attached(&mut self) {
        self.attached = true;
    }

    pub fn clear(&mut self) {
        self.typed.clear();
        self.unknown = false;
        self.attached = false;
    }

    /// Whether something may still be there. `screen` is what the program shows: typed text that is
    /// not on the rows of its input was taken away by the program.
    pub fn has_text(&self, screen: &str) -> bool {
        if self.unknown || self.attached {
            return true;
        }
        // Without the white space and the edges that the program draws around it.
        let bare = |text: &str| -> Vec<char> {
            text.chars()
                .filter(|c| !c.is_whitespace() && !"│┃|>❯›".contains(*c))
                .collect()
        };
        let typed = bare(&self.typed);
        // Its end only, so that a row that wraps rarely cuts it apart.
        let tail: String = typed[typed.len().saturating_sub(6)..].iter().collect();
        !typed.is_empty()
            && bare(&input_rows(screen))
                .iter()
                .collect::<String>()
                .contains(&tail)
    }
}

/// Whether the key of this control sequence moves in the line or changes it. Reports of the terminal,
/// the pages, the function keys and Shift+Tab do not.
fn edits(sequence: &str) -> bool {
    if sequence.starts_with(['?', '>', '<']) {
        return false;
    }
    match sequence.chars().next_back() {
        // Arrows, Home and End, with or without Ctrl, Shift or Alt.
        Some('A' | 'B' | 'C' | 'D' | 'F' | 'H') => true,
        // Home, Insert, Delete and End.
        Some('~') => matches!(
            sequence.split([';', '~']).next(),
            Some("1" | "2" | "3" | "4" | "7" | "8")
        ),
        _ => false,
    }
}

/// The rows of the program's input: from the last one that starts with a prompt to the edge under it.
/// The whole screen when no prompt is on it.
fn input_rows(screen: &str) -> String {
    let rows: Vec<&str> = screen.lines().collect();
    let prompt = |row: &&str| {
        row.trim_start_matches(|c: char| c.is_whitespace() || "│┃|".contains(c))
            .starts_with(['>', '❯', '›'])
    };
    let Some(first) = rows.iter().rposition(prompt) else {
        return screen.to_string();
    };
    let edge = |row: &&str| {
        let row = row.trim();
        !row.is_empty() && row.chars().all(|c| "─━╭╮╰╯└┘┌┐".contains(c))
    };
    let shown: Vec<&str> = rows[first..]
        .iter()
        .take_while(|row| !edge(row))
        .copied()
        .collect();
    shown.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(data: &[&str]) -> InputLine {
        let mut line = InputLine::default();
        data.iter().for_each(|d| line.sent(d));
        line
    }

    #[test]
    fn typed_text_stays_until_it_is_sent_or_cleared() {
        let screen = "│ > fix the upload   │";
        assert!(after(&["f", "i", "x", " the upload"]).has_text(screen));
        assert!(!after(&["fix the upload", "\r"]).has_text(screen));
        assert!(!after(&["fix", "\x03"]).has_text(screen));
        assert!(!after(&["fix", "\x15"]).has_text(screen));
        assert!(!after(&["ab", "\x7f", "\x7f"]).has_text("> ab"));
        assert!(!after(&["   "]).has_text(">    "));
        // Alt+Enter and Shift+Enter make a new line of the same message.
        assert!(after(&["fix", "\x1b\r"]).has_text("> fix"));
        // A paste, also of several lines.
        assert!(after(&["\x1b[200~one\rtwo\x1b[201~"]).has_text("> one\n  two"));
    }

    #[test]
    fn what_the_terminal_answers_by_itself_is_not_typing() {
        let answers = [
            "\x1b[I",
            "\x1b[O",
            "\x1b[24;80R",
            "\x1b[?62;22c",
            "\x1b]11;rgb:1e/1e/1e\x1b\\",
            "\x1bP>|VTE(7600)\x1b\\",
            "\x1b[<0;10;5M",
            "\x1b[M !!",
            "\x1b[6~",
            "\x1b[Z",
            "\x1b",
        ];
        assert!(!after(&answers).has_text("> anything"));
    }

    #[test]
    fn a_word_taken_away_leaves_the_rest_of_the_line() {
        for take in ["\x17", "\x1b\x7f", "\x1b\x08"] {
            let line = after(&["fix the upload", take]);
            assert!(line.has_text("> fix the "), "{take:?}");
            assert!(
                !after(&["upload ", take]).has_text("> Try \"upload\""),
                "{take:?}"
            );
            // A program may take less than a word of punctuation: only letters and digits go.
            assert!(after(&["src/upload", take]).has_text("> src/"), "{take:?}");
        }
    }

    #[test]
    fn after_an_editing_key_the_line_may_have_text_until_it_is_sent_or_cleared() {
        let keys = [
            "\x1b[A",
            "\x1b[B",
            "\x1b[C",
            "\x1b[D",
            "\x1bOA",
            "\x1bOH",
            "\x1b[H",
            "\x1b[F",
            "\x1b[1~",
            "\x1b[3~",
            "\x1b[4~",
            "\x1b[1;5D",
            "\x1bb",
            "\x01",
            "\x05",
            "\x0b",
            "\x19",
            "\x12",
            "\t",
        ];
        for key in keys {
            assert!(after(&[key]).has_text(">"), "{key:?}");
            assert!(
                after(&["fix", key, "\x7f\x7f\x7f"]).has_text("> "),
                "{key:?}"
            );
            for end in ["\r", "\x03", "\x15"] {
                assert!(
                    !after(&["fix", key, end]).has_text("> fix"),
                    "{key:?} {end:?}"
                );
            }
        }
        assert!(!after(&["\x0c", "\x0f"]).has_text(">"));
    }

    #[test]
    fn only_the_rows_of_the_input_are_looked_at() {
        let line = after(&["upload"]);
        let higher = "> fix the upload\n\n● The upload works now.\n╭──────╮\n│ >    │\n╰──────╯\n  ? for shortcuts";
        assert!(!line.has_text(higher));
        let below = "╭──────╮\n│ >    │\n╰──────╯\n  upload an image with ctrl+v";
        assert!(!line.has_text(below));
        assert!(line.has_text("● Done.\n╭──────╮\n│ > upload │\n╰──────╯"));
        assert!(line.has_text("› upload\n\n  100% context left"));
        // With no prompt on the screen it is not known which rows are the input.
        assert!(line.has_text("$ echo\nupload"));
    }

    #[test]
    fn a_pasted_path_counts_until_the_line_is_sent() {
        let mut line = after(&["\x1b[200~'/work/picture-1.png' \x1b[201~"]);
        line.attached();
        // The program shows the picture in words of its own.
        assert!(line.has_text("> [Image #1]"));
        line.sent("\r");
        assert!(!line.has_text("> [Image #1]"));
    }

    #[test]
    fn text_that_the_program_took_away_does_not_count() {
        assert!(!after(&["fix the upload"]).has_text("> Try \"fix lint errors\""));
        // Wrapped over two rows of the input box.
        assert!(
            after(&["send every part again"]).has_text("│ > send every pa │\n│   rt again      │")
        );
    }
}
