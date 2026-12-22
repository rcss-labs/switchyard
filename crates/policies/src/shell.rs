//! A small, conservative bash parser.
//!
//! It flattens a command line into the list of simple commands that may run:
//! pipelines, lists, subshells, command and process substitutions, backticks,
//! heredocs and compound-command keywords are all seen through. Anything it does
//! not understand (unterminated quotes, `case`, function definitions, ...) sets
//! `error`, and callers must then treat the whole command as unknown (`ask`).
//!
//! Literal `NAME=value` assignments are tracked so `P=prod; aws --profile $P` resolves.
//! Anything that cannot be resolved statically is marked `unresolved`.

use std::collections::HashMap;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Word {
    pub text: String,
    /// Part of the value is unknown at parse time ($var, $(..), braces, ...).
    pub unresolved: bool,
    /// Char index in `text` where the first unresolved part sits.
    pub first_unresolved: Option<usize>,
    /// Unquoted glob characters are present.
    pub glob: bool,
    pub quoted: bool,
}

impl Word {
    pub fn literal(text: &str) -> Self {
        Word {
            text: text.to_string(),
            ..Word::default()
        }
    }
    /// The word is fully known and safe to match against names and paths.
    pub fn is_literal(&self) -> bool {
        !self.unresolved && !self.glob
    }
    pub fn starts_unresolved(&self) -> bool {
        self.first_unresolved == Some(0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Redirect {
    /// `>`, `>>`, `>|`, `&>`, `&>>`, `<`, `<>`, `<<`, `<<-`, `<<<`, `>&`, `<&`
    pub op: String,
    pub target: Word,
    /// Index into `Parsed::heredocs` for `<<` and `<<-`.
    pub heredoc: Option<usize>,
}

impl Redirect {
    pub fn writes(&self) -> bool {
        matches!(
            self.op.as_str(),
            ">" | ">>" | ">|" | "&>" | "&>>" | "<>" | ">&"
        )
    }
    pub fn reads(&self) -> bool {
        matches!(self.op.as_str(), "<" | "<>" | "<&")
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cmd {
    /// `NAME=value` prefixes or standalone assignments, in order.
    pub assigns: Vec<(String, Word)>,
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
    /// Directly follows `&&`: it only runs if the previous command succeeded.
    pub after_and: bool,
    /// Every connector between the start of this `;`-separated chain and here is `&&`, so it
    /// runs only if everything before it in the chain succeeded.
    pub and_only: bool,
    /// Part of a `$(...)` or `<(...)`: it runs apart, so its `cd` changes nothing for what follows.
    pub in_subst: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Heredoc {
    pub body: String,
}

#[derive(Debug, Clone, Default)]
pub struct Parsed {
    /// Names of every variable whose expansion was not resolved statically.
    pub vars: Vec<String>,
    pub cmds: Vec<Cmd>,
    pub heredocs: Vec<Heredoc>,
    pub error: Option<String>,
}

pub fn parse(script: &str) -> Parsed {
    parse_with_env(script, &seed_env())
}

pub fn seed_env() -> HashMap<String, String> {
    let mut env = HashMap::new();
    if let Some(home) = crate::paths::home_dir() {
        env.insert("HOME".to_string(), home.to_string_lossy().to_string());
    }
    env
}

pub fn parse_with_env(script: &str, env: &HashMap<String, String>) -> Parsed {
    let mut parser = Parser::new(script, env.clone());
    parser.parse_commands(false);
    Parsed {
        vars: parser.vars,
        cmds: parser.out,
        heredocs: parser.heredocs,
        error: parser.err,
    }
}

struct PendingHeredoc {
    id: usize,
    delim: String,
    expand: bool,
    strip_tabs: bool,
}

struct Parser {
    s: Vec<char>,
    i: usize,
    env: HashMap<String, String>,
    out: Vec<Cmd>,
    vars: Vec<String>,
    heredocs: Vec<Heredoc>,
    pending: Vec<PendingHeredoc>,
    err: Option<String>,
    cur: Cmd,
    conditional: bool,
    pending_and: bool,
    pure_and: bool,
    /// How many substitutions the parser is in.
    substs: u32,
    depth: u32,
    discard_words: bool,
    in_dbl_bracket: bool,
    nesting: u32,
    /// `for NAME in WORDS`: the name, the words seen so far, and whether `in` was seen.
    for_capture: Option<(String, Vec<Word>, bool)>,
    /// Command substitutions seen since the current `for` began, and how many of them were a
    /// plain `ls` of paths (whose output is a list of names, never of paths).
    for_substs: (usize, usize),
    /// Loop variables whose values are the (statically known) words of their list.
    loop_vars: std::collections::HashSet<String>,
}

const MAX_NESTING: u32 = 24;

fn is_name(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl Parser {
    fn new(script: &str, env: HashMap<String, String>) -> Self {
        Parser {
            s: script.chars().collect(),
            i: 0,
            env,
            out: Vec::new(),
            vars: Vec::new(),
            heredocs: Vec::new(),
            pending: Vec::new(),
            err: None,
            cur: Cmd::default(),
            conditional: false,
            pending_and: false,
            pure_and: true,
            substs: 0,
            depth: 0,
            discard_words: false,
            in_dbl_bracket: false,
            nesting: 0,
            for_capture: None,
            for_substs: (0, 0),
            loop_vars: Default::default(),
        }
    }

    /// Takes over the commands (and heredocs) a sub-parser found, fixing heredoc ids.
    fn merge(&mut self, mut sub: Parser) {
        let base = self.heredocs.len();
        for cmd in &mut sub.out {
            for r in &mut cmd.redirects {
                if let Some(id) = r.heredoc.as_mut() {
                    *id += base;
                }
            }
        }
        self.out.extend(sub.out);
        self.vars.extend(sub.vars);
        self.heredocs.extend(sub.heredocs);
        if let Some(e) = sub.err {
            self.fail(&e);
        }
    }

    fn fail(&mut self, why: &str) {
        if self.err.is_none() {
            self.err = Some(why.to_string());
        }
    }

    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }
    fn peek_at(&self, n: usize) -> Option<char> {
        self.s.get(self.i + n).copied()
    }

    fn finish_cmd(&mut self) {
        let mut cmd = std::mem::take(&mut self.cur);
        self.discard_words = false;
        self.finish_for_list();
        if cmd.words.is_empty() && cmd.assigns.is_empty() && cmd.redirects.is_empty() {
            return;
        }
        cmd.after_and = std::mem::take(&mut self.pending_and);
        cmd.and_only = self.pure_and && self.substs == 0;
        cmd.in_subst = self.substs > 0;
        let name = cmd.words.first().map(|w| w.text.as_str()).unwrap_or("");
        if cmd.words.is_empty() {
            for (n, v) in &cmd.assigns {
                self.set_var(n, v);
            }
        } else if matches!(
            name,
            "export" | "declare" | "typeset" | "local" | "readonly"
        ) {
            for w in cmd.words.iter().skip(1) {
                if let Some((n, v)) = split_assignment(w) {
                    self.set_var(&n, &v);
                }
            }
        } else if name == "unset" || name == "read" {
            for w in cmd.words.iter().skip(1) {
                if !w.text.starts_with('-') {
                    self.env.remove(&w.text);
                }
            }
        }
        self.out.push(cmd);
    }

    fn set_var(&mut self, name: &str, value: &Word) {
        if self.conditional || value.unresolved || value.glob {
            self.env.remove(name);
        } else {
            self.env.insert(name.to_string(), value.text.clone());
        }
    }

    /// The commands of a `$(...)` or `<(...)`, which leave the chain around them as it is.
    fn parse_substitution(&mut self) {
        let chain = (self.pending_and, self.pure_and);
        self.substs += 1;
        self.parse_commands(true);
        self.substs -= 1;
        (self.pending_and, self.pure_and) = chain;
    }

    pub fn parse_commands(&mut self, in_subst: bool) {
        self.nesting += 1;
        if self.nesting > MAX_NESTING {
            self.fail("nesting too deep");
            self.nesting -= 1;
            return;
        }
        let start_depth = self.depth;
        self.depth = 0;
        loop {
            if self.err.is_some() {
                break;
            }
            while matches!(self.peek(), Some(' ') | Some('\t') | Some('\r')) {
                self.i += 1;
            }
            let c = match self.peek() {
                None => {
                    self.finish_cmd();
                    if in_subst {
                        self.fail("unterminated substitution");
                    }
                    break;
                }
                Some(c) => c,
            };
            if self.in_dbl_bracket && matches!(c, '(' | ')' | '&' | '|') {
                self.i += 1;
                continue;
            }
            match c {
                '\\' if self.peek_at(1) == Some('\n') => self.i += 2,
                '#' => {
                    while !matches!(self.peek(), None | Some('\n')) {
                        self.i += 1;
                    }
                }
                '\n' => {
                    self.i += 1;
                    self.finish_cmd();
                    self.pure_and = true;
                    self.read_pending_heredocs();
                }
                ';' => {
                    if self.peek_at(1) == Some(';') || self.peek_at(1) == Some('&') {
                        self.fail("case statement");
                        break;
                    }
                    self.i += 1;
                    self.finish_cmd();
                    self.pure_and = true;
                }
                '&' if self.peek_at(1) == Some('>') => self.parse_redirect(),
                '&' => {
                    let is_and = self.peek_at(1) == Some('&');
                    self.i += if is_and { 2 } else { 1 };
                    self.finish_cmd();
                    self.conditional = true;
                    self.pending_and = is_and;
                    if !is_and {
                        self.pure_and = false;
                    }
                }
                '|' => {
                    self.i += if matches!(self.peek_at(1), Some('|') | Some('&')) {
                        2
                    } else {
                        1
                    };
                    self.finish_cmd();
                    self.conditional = true;
                    self.pure_and = false;
                }
                '(' if self.peek_at(1) != Some('(') && !self.cur.words.is_empty() => {
                    self.fail("function definition");
                    break;
                }
                '(' if self.cur.words.is_empty() && self.array_assignment_pending() => {
                    self.skip_array_literal();
                }
                '(' => {
                    self.i += 1;
                    self.finish_cmd();
                    self.conditional = true;
                    self.depth += 1;
                }
                ')' => {
                    self.i += 1;
                    self.finish_cmd();
                    // a `cd` in the subshell ended with it
                    self.pure_and = false;
                    if self.depth > 0 {
                        self.depth -= 1;
                    } else if in_subst {
                        break;
                    } else {
                        self.fail("unbalanced parenthesis");
                        break;
                    }
                }
                '<' | '>' => {
                    if self.peek_at(1) == Some('(') {
                        self.i += 2;
                        let saved_cur = std::mem::take(&mut self.cur);
                        let saved_discard = std::mem::replace(&mut self.discard_words, false);
                        let saved_bracket = std::mem::replace(&mut self.in_dbl_bracket, false);
                        self.parse_substitution();
                        self.cur = saved_cur;
                        self.discard_words = saved_discard;
                        self.in_dbl_bracket = saved_bracket;
                        self.push_word(Word {
                            text: String::new(),
                            unresolved: true,
                            first_unresolved: Some(0),
                            ..Word::default()
                        });
                    } else if self.in_dbl_bracket {
                        self.i += 1;
                    } else {
                        self.parse_redirect();
                    }
                }
                _ => {
                    // `2>file` style descriptor prefixes
                    let digits = self.s[self.i..]
                        .iter()
                        .take_while(|c| c.is_ascii_digit())
                        .count();
                    if digits > 0 && matches!(self.peek_at(digits), Some('<') | Some('>')) {
                        self.i += digits;
                        continue;
                    }
                    let word = self.read_word();
                    if self.err.is_some() {
                        break;
                    }
                    self.handle_word(word);
                }
            }
        }
        self.depth = start_depth;
        self.nesting -= 1;
    }

    fn array_assignment_pending(&self) -> bool {
        self.i > 0 && self.s[self.i - 1] == '=' && !self.cur.assigns.is_empty()
    }

    fn skip_array_literal(&mut self) {
        self.i += 1;
        let mut level = 1;
        while level > 0 {
            match self.peek() {
                None => {
                    self.fail("unterminated array");
                    return;
                }
                Some('(') => {
                    level += 1;
                    self.i += 1;
                }
                Some(')') => {
                    level -= 1;
                    self.i += 1;
                }
                Some(c) if c.is_whitespace() => self.i += 1,
                Some(_) => {
                    let _ = self.read_word();
                    if self.err.is_some() {
                        return;
                    }
                }
            }
        }
        if let Some((_, v)) = self.cur.assigns.last_mut() {
            v.unresolved = true;
            v.first_unresolved = Some(0);
        }
    }

    /// The list of a `for` loop is over: bind the loop variable to its words when they are all
    /// known, and have every path-like word checked as if it were an argument to `ls`.
    fn finish_for_list(&mut self) {
        let Some((name, list, _)) = self.for_capture.take() else {
            return;
        };
        // `for f in $(ls dir)`: every item is a file name, so `dir/$f` stays inside `dir`
        let (substs, plain_ls) = self.for_substs;
        if list.len() == 1
            && list[0].unresolved
            && list[0].text.is_empty()
            && substs > 0
            && substs == plain_ls
        {
            self.env.insert(name.clone(), "_item_".to_string());
            self.loop_vars.insert(name);
            return;
        }
        let known = !list.is_empty()
            && list
                .iter()
                .all(|w| !w.unresolved && !w.text.contains(char::is_whitespace));
        if !known {
            return;
        }
        for word in &list {
            if word.text.contains('/') || word.text.starts_with('~') || word.text.starts_with('.') {
                self.out.push(Cmd {
                    words: vec![Word::literal("ls"), word.clone()],
                    ..Cmd::default()
                });
            }
        }
        self.env.insert(name.clone(), list[0].text.clone());
        self.loop_vars.insert(name);
    }

    fn push_word(&mut self, word: Word) {
        if self.discard_words {
            if let Some((_, list, seen_in)) = self.for_capture.as_mut() {
                if !*seen_in {
                    *seen_in = true;
                } else {
                    list.push(word);
                }
            }
            return;
        }
        self.cur.words.push(word);
    }

    fn handle_word(&mut self, word: Word) {
        let command_position = self.cur.words.is_empty() && !self.discard_words;
        if self.in_dbl_bracket {
            if word.text == "]]" && !word.quoted {
                self.in_dbl_bracket = false;
            }
            return;
        }
        if command_position && !word.quoted && !word.unresolved {
            match word.text.as_str() {
                "if" | "then" | "else" | "elif" | "while" | "until" | "do" => {
                    self.finish_cmd();
                    self.conditional = true;
                    return;
                }
                "fi" | "done" | "{" | "}" | "!" | "time" => {
                    // what follows says nothing about a `cd` that may not have run, or failed
                    if matches!(word.text.as_str(), "fi" | "done" | "}" | "!") {
                        self.pure_and = false;
                    }
                    return;
                }
                "for" | "select" => {
                    self.conditional = true;
                    self.discard_words = true;
                    // the loop variable is unknown inside the body
                    let save = self.i;
                    while matches!(self.peek(), Some(' ') | Some('\t')) {
                        self.i += 1;
                    }
                    let name = self.read_word();
                    if is_name(&name.text) {
                        self.env.remove(&name.text);
                        self.for_substs = (0, 0);
                        self.for_capture = Some((name.text.clone(), Vec::new(), false));
                    } else {
                        self.i = save;
                    }
                    return;
                }
                "case" | "function" | "coproc" => {
                    self.fail("unsupported shell construct");
                    return;
                }
                "[[" => {
                    self.in_dbl_bracket = true;
                    self.cur.words.push(Word::literal("[["));
                    return;
                }
                _ => {}
            }
            if let Some((name, value)) = split_assignment(&word) {
                self.cur.assigns.push((name, value));
                return;
            }
        }
        self.push_word(word);
    }

    fn parse_redirect(&mut self) {
        let rest: String = self.s[self.i..].iter().take(4).collect();
        let op = [
            "<<<", "<<-", "<<", "<&", "<>", "<", ">>", ">&", ">|", "&>>", "&>", ">",
        ]
        .into_iter()
        .find(|op| rest.starts_with(op))
        .unwrap_or(">");
        self.i += op.len();
        while matches!(self.peek(), Some(' ') | Some('\t')) {
            self.i += 1;
        }
        let target = self.read_word();
        if self.err.is_some() {
            return;
        }
        if target.text.is_empty() && !target.unresolved {
            self.fail("redirect without target");
            return;
        }
        if self.discard_words {
            return;
        }
        let mut redirect = Redirect {
            op: op.to_string(),
            target,
            heredoc: None,
        };
        if op == "<<" || op == "<<-" {
            let id = self.heredocs.len();
            self.heredocs.push(Heredoc::default());
            self.pending.push(PendingHeredoc {
                id,
                delim: redirect.target.text.clone(),
                expand: !redirect.target.quoted,
                strip_tabs: op == "<<-",
            });
            redirect.heredoc = Some(id);
        }
        let fd_dup = matches!(op, "<&" | ">&")
            && (redirect.target.text == "-"
                || redirect.target.text.chars().all(|c| c.is_ascii_digit()));
        if !fd_dup {
            self.cur.redirects.push(redirect);
        }
    }

    fn read_pending_heredocs(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        for p in pending {
            let mut lines: Vec<String> = Vec::new();
            loop {
                if self.i >= self.s.len() {
                    break;
                }
                let start = self.i;
                while !matches!(self.peek(), None | Some('\n')) {
                    self.i += 1;
                }
                let line: String = self.s[start..self.i].iter().collect();
                if self.peek() == Some('\n') {
                    self.i += 1;
                }
                let compare = if p.strip_tabs {
                    line.trim_start_matches('\t')
                } else {
                    line.as_str()
                };
                if compare == p.delim {
                    break;
                }
                lines.push(line);
            }
            let body = lines.join("\n");
            if p.expand {
                // unquoted heredocs run $(...) and backticks in the body
                let mut sub = Parser::new(&body, self.env.clone());
                sub.nesting = self.nesting;
                sub.read_dquoted(None);
                self.merge(sub);
            }
            self.heredocs[p.id].body = body;
        }
    }

    /// Reads a word, expanding what can be resolved. Stops at unquoted blanks and operators.
    fn read_word(&mut self) -> Word {
        let mut w = Word::default();
        while let Some(c) = self.peek() {
            match c {
                ' ' | '\t' | '\n' | '\r' | ';' | '&' | '|' | '<' | '>' | '(' | ')' => {
                    break;
                }
                '\\' => {
                    self.i += 1;
                    match self.peek() {
                        Some('\n') => self.i += 1,
                        Some(n) => {
                            w.text.push(n);
                            w.quoted = true;
                            self.i += 1;
                        }
                        None => w.text.push('\\'),
                    }
                }
                '\'' => {
                    self.i += 1;
                    w.quoted = true;
                    loop {
                        match self.peek() {
                            None => {
                                self.fail("unterminated single quote");
                                return w;
                            }
                            Some('\'') => {
                                self.i += 1;
                                break;
                            }
                            Some(ch) => {
                                w.text.push(ch);
                                self.i += 1;
                            }
                        }
                    }
                }
                '"' => {
                    self.i += 1;
                    w.quoted = true;
                    let part = self.read_dquoted(Some('"'));
                    append(&mut w, part);
                    if self.err.is_some() {
                        return w;
                    }
                }
                '`' => {
                    let part = self.read_backtick();
                    append(&mut w, part);
                    if self.err.is_some() {
                        return w;
                    }
                }
                '$' => {
                    let part = self.read_dollar(false);
                    append(&mut w, part);
                    if self.err.is_some() {
                        return w;
                    }
                }
                '*' | '?' | '[' => {
                    w.glob = true;
                    w.text.push(c);
                    self.i += 1;
                }
                '{' => {
                    // brace expansion: {a,b} or {1..3}
                    let mut j = self.i + 1;
                    let mut expands = false;
                    while let Some(&ch) = self.s.get(j) {
                        if ch == '}' {
                            break;
                        }
                        if ch == ',' || (ch == '.' && self.s.get(j + 1) == Some(&'.')) {
                            expands = true;
                        }
                        if ch.is_whitespace() || ch == ';' {
                            expands = false;
                            break;
                        }
                        j += 1;
                    }
                    if expands && self.s.get(j) == Some(&'}') {
                        let at = w.text.chars().count();
                        w.unresolved = true;
                        w.first_unresolved.get_or_insert(at);
                        w.text.push('{');
                        w.glob = true;
                    } else {
                        w.text.push('{');
                    }
                    self.i += 1;
                }
                other => {
                    w.text.push(other);
                    self.i += 1;
                }
            }
        }
        w
    }

    /// Body of a double-quoted string (or heredoc when `end` is `None`).
    fn read_dquoted(&mut self, end: Option<char>) -> Word {
        let mut w = Word::default();
        loop {
            let Some(c) = self.peek() else {
                if end.is_some() {
                    self.fail("unterminated double quote");
                }
                break;
            };
            if Some(c) == end {
                self.i += 1;
                break;
            }
            match c {
                '\\' => {
                    self.i += 1;
                    match self.peek() {
                        Some(n @ ('$' | '`' | '"' | '\\')) => {
                            w.text.push(n);
                            self.i += 1;
                        }
                        Some('\n') => self.i += 1,
                        _ => w.text.push('\\'),
                    }
                }
                '`' => {
                    let part = self.read_backtick();
                    append(&mut w, part);
                }
                '$' => {
                    let part = self.read_dollar(true);
                    append(&mut w, part);
                }
                other => {
                    w.text.push(other);
                    self.i += 1;
                }
            }
            if self.err.is_some() {
                break;
            }
        }
        w.quoted = true;
        w
    }

    fn unresolved_part() -> Word {
        Word {
            text: String::new(),
            unresolved: true,
            first_unresolved: Some(0),
            ..Word::default()
        }
    }

    fn read_backtick(&mut self) -> Word {
        self.i += 1;
        let mut inner = String::new();
        loop {
            match self.peek() {
                None => {
                    self.fail("unterminated backtick");
                    break;
                }
                Some('`') => {
                    self.i += 1;
                    break;
                }
                Some('\\') => {
                    self.i += 1;
                    match self.peek() {
                        Some(n @ ('`' | '$' | '\\')) => {
                            inner.push(n);
                            self.i += 1;
                        }
                        _ => inner.push('\\'),
                    }
                }
                Some(c) => {
                    inner.push(c);
                    self.i += 1;
                }
            }
        }
        if self.err.is_none() {
            let mut sub = Parser::new(&inner, self.env.clone());
            sub.nesting = self.nesting;
            sub.substs = self.substs + 1;
            sub.parse_commands(false);
            self.merge(sub);
        }
        Self::unresolved_part()
    }

    fn read_dollar(&mut self, in_dquote: bool) -> Word {
        // at '$'
        match self.peek_at(1) {
            Some('(') => {
                if self.peek_at(2) == Some('(') {
                    // arithmetic: scan to the matching "))" and look for nested substitutions
                    self.i += 3;
                    let mut level = 0;
                    let start = self.i;
                    while let Some(c) = self.peek() {
                        if c == '(' {
                            level += 1;
                        }
                        if c == ')' {
                            if level == 0 && self.peek_at(1) == Some(')') {
                                break;
                            }
                            level -= 1;
                        }
                        self.i += 1;
                    }
                    if self.peek().is_none() {
                        self.fail("unterminated arithmetic");
                        return Self::unresolved_part();
                    }
                    let inner: String = self.s[start..self.i].iter().collect();
                    self.i += 2;
                    let mut sub = Parser::new(&inner, self.env.clone());
                    sub.nesting = self.nesting;
                    sub.read_dquoted(None);
                    self.merge(sub);
                    return Self::unresolved_part();
                }
                self.i += 2;
                let saved_cur = std::mem::take(&mut self.cur);
                let saved_discard = std::mem::replace(&mut self.discard_words, false);
                let saved_cond = self.conditional;
                let saved_bracket = std::mem::replace(&mut self.in_dbl_bracket, false);
                let before = self.out.len();
                // the substitution's own commands must not end the enclosing `for` list
                let saved_for = self.for_capture.take();
                let saved_substs = self.for_substs;
                self.parse_substitution();
                self.for_capture = saved_for;
                self.for_substs = saved_substs;
                self.for_substs.0 += 1;
                if self.err.is_none() && is_plain_ls(&self.out[before..]) {
                    self.for_substs.1 += 1;
                }
                self.in_dbl_bracket = saved_bracket;
                self.cur = saved_cur;
                self.discard_words = saved_discard;
                self.conditional = saved_cond;
                Self::unresolved_part()
            }
            Some('{') => {
                self.i += 2;
                let start = self.i;
                let mut level = 1;
                while let Some(c) = self.peek() {
                    match c {
                        '{' => level += 1,
                        '}' => {
                            level -= 1;
                            if level == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    self.i += 1;
                }
                if self.peek().is_none() {
                    self.fail("unterminated parameter expansion");
                    return Self::unresolved_part();
                }
                let inner: String = self.s[start..self.i].iter().collect();
                self.i += 1;
                if is_name(&inner) {
                    return self.lookup(&inner, in_dquote);
                }
                // complex expansion: look for substitutions inside, value unknown
                if inner.contains("$(") || inner.contains('`') {
                    let mut sub = Parser::new(&inner, self.env.clone());
                    sub.nesting = self.nesting;
                    sub.read_dquoted(None);
                    self.merge(sub);
                }
                Self::unresolved_part()
            }
            Some('\'') => {
                // $'...' ANSI-C quoting: value not decoded
                self.i += 2;
                while let Some(c) = self.peek() {
                    self.i += 1;
                    if c == '\\' {
                        self.i += 1;
                    } else if c == '\'' {
                        return Self::unresolved_part();
                    }
                }
                self.fail("unterminated ANSI-C quote");
                Self::unresolved_part()
            }
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                self.i += 1;
                let start = self.i;
                while matches!(self.peek(), Some(ch) if ch.is_ascii_alphanumeric() || ch == '_') {
                    self.i += 1;
                }
                let name: String = self.s[start..self.i].iter().collect();
                self.lookup(&name, in_dquote)
            }
            Some(c)
                if c.is_ascii_digit() || matches!(c, '@' | '*' | '#' | '?' | '$' | '!' | '-') =>
            {
                self.i += 2;
                Self::unresolved_part()
            }
            _ => {
                self.i += 1;
                Word::literal("$")
            }
        }
    }

    fn lookup(&mut self, name: &str, in_dquote: bool) -> Word {
        self.vars.push(name.to_string());
        if self.loop_vars.contains(name) {
            if let Some(v) = self.env.get(name) {
                let mut word = Word::literal(v);
                word.glob = !in_dquote && v.contains(|c: char| "*?[".contains(c));
                return word;
            }
        }
        match self.env.get(name) {
            Some(v)
                if in_dquote || !v.contains(|c: char| c.is_whitespace() || "*?[".contains(c)) =>
            {
                Word::literal(v)
            }
            _ => Self::unresolved_part(),
        }
    }
}

fn append(w: &mut Word, part: Word) {
    if part.unresolved {
        let at = w.text.chars().count() + part.first_unresolved.unwrap_or(0);
        w.unresolved = true;
        w.first_unresolved.get_or_insert(at);
    }
    if part.glob {
        w.glob = true;
    }
    w.quoted |= part.quoted;
    w.text.push_str(&part.text);
}

/// `NAME=value` as a (name, value-word) pair.
pub fn split_assignment(word: &Word) -> Option<(String, Word)> {
    let eq = word.text.find('=')?;
    let name = word.text[..eq].trim_end_matches('+');
    if !is_name(name) {
        return None;
    }
    let skip = word.text[..=eq].chars().count();
    let value_text: String = word.text[eq + 1..].to_string();
    let first_unresolved = word.first_unresolved.and_then(|p| p.checked_sub(skip)).or(
        if word.first_unresolved.is_some_and(|p| p < skip) {
            Some(0)
        } else {
            None
        },
    );
    Some((
        name.to_string(),
        Word {
            text: value_text,
            unresolved: word.unresolved,
            first_unresolved,
            glob: word.glob,
            quoted: word.quoted,
        },
    ))
}

/// A substitution that is exactly `ls` or `ls -1` of literal paths: its output is names only
/// (hidden files and recursion would need other flags).
fn is_plain_ls(cmds: &[Cmd]) -> bool {
    let [cmd] = cmds else { return false };
    cmd.assigns.is_empty()
        && cmd.redirects.is_empty()
        && cmd.words.first().is_some_and(|w| w.text == "ls")
        && cmd.words[1..]
            .iter()
            .all(|w| w.is_literal() && (w.text == "-1" || !w.text.starts_with('-')))
}
