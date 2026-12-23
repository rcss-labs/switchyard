//! What the owner has typed into an agent's input line and not sent, as far as the app can know it:
//! from the keys that went to the terminal, checked against its screen. Text that the program puts
//! there itself (history, completion) is not seen. No GTK.

#[derive(Debug, Default, Clone)]
pub struct InputLine {
    typed: String,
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
                            _ => {}
                        }
                    }
                    Some('O') => {
                        rest.next();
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
                    _ => {}
                },
                '\r' | '\n' if pasting => self.typed.push('\n'),
                '\r' | '\x03' | '\x15' => self.typed.clear(),
                '\x7f' | '\x08' => {
                    self.typed.pop();
                }
                c if !c.is_control() => self.typed.push(c),
                _ => {}
            }
        }
    }

    pub fn clear(&mut self) {
        self.typed.clear();
    }

    /// Whether something is still there. `screen` is what the program shows: typed text that is not
    /// on it was taken away by the program.
    pub fn has_text(&self, screen: &str) -> bool {
        // Without the white space and the edges that the program draws around it.
        let bare = |text: &str| -> Vec<char> {
            text.chars()
                .filter(|c| !c.is_whitespace() && !"│┃|>❯›".contains(*c))
                .collect()
        };
        let typed = bare(&self.typed);
        // Its end only, so that a row that wraps rarely cuts it apart.
        let tail: String = typed[typed.len().saturating_sub(6)..].iter().collect();
        !typed.is_empty() && bare(screen).iter().collect::<String>().contains(&tail)
    }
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
            "\x1b[A",
            "\x1bOB",
            "\x1b",
        ];
        assert!(!after(&answers).has_text("> anything"));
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
