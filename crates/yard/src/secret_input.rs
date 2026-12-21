//! Reading a secret without echo (terminal) or from one line of stdin (pipe).

use std::io::{BufRead, IsTerminal, Write};

const MAX_SECRET_BYTES: usize = 8192;

pub fn read_secret(prompt: &str) -> Result<String, String> {
    let stdin = std::io::stdin();
    let line = if stdin.is_terminal() {
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
        let restore = EchoOff::new();
        let mut line = String::new();
        let result = stdin.lock().read_line(&mut line);
        drop(restore);
        eprintln!();
        result.map_err(|e| format!("cannot read the token: {e}"))?;
        line
    } else {
        let mut line = String::new();
        stdin
            .lock()
            .read_line(&mut line)
            .map_err(|e| format!("cannot read the token: {e}"))?;
        line
    };
    let token = line.trim_end_matches(['\n', '\r']).to_string();
    if token.is_empty() {
        return Err("no token was given".into());
    }
    if token.len() > MAX_SECRET_BYTES {
        return Err("the token is too long".into());
    }
    Ok(token)
}

/// Turns terminal echo off until dropped.
struct EchoOff {
    original: Option<libc::termios>,
}

impl EchoOff {
    fn new() -> Self {
        // SAFETY: plain libc calls on stdin with a zeroed, then filled-in, termios struct.
        unsafe {
            let mut term: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut term) != 0 {
                return Self { original: None };
            }
            let original = term;
            term.c_lflag &= !libc::ECHO;
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &term);
            Self {
                original: Some(original),
            }
        }
    }
}

impl Drop for EchoOff {
    fn drop(&mut self) {
        if let Some(original) = &self.original {
            // SAFETY: restores the attributes read in `new`.
            unsafe {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, original);
            }
        }
    }
}
