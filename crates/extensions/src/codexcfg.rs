//! Reading the installed plugins out of Codex's `config.toml` without a TOML parser (none is
//! in the dependency tree). Only table headers and `enabled` flags are looked at; no other
//! value in the file is read, kept or returned, because the file can hold secrets.

use crate::util::is_valid_name;

#[derive(Debug, PartialEq, Eq)]
pub struct ConfiguredPlugin {
    pub name: String,
    pub marketplace: String,
    pub enabled: bool,
}

/// The keys of a `[a."b.c"]` table header, or `None` when the line is not one.
fn table_header(line: &str) -> Option<Vec<String>> {
    let line = line.trim();
    if !line.starts_with('[') || line.starts_with("[[") {
        return None;
    }
    let mut chars = line[1..].chars().peekable();
    let mut keys = vec![];
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let mut key = String::new();
        if chars.next_if_eq(&'"').is_some() {
            loop {
                match chars.next()? {
                    '\\' => key.push(chars.next()?),
                    '"' => break,
                    c => key.push(c),
                }
            }
        } else {
            while let Some(c) =
                chars.next_if(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            {
                key.push(c);
            }
            if key.is_empty() {
                return None;
            }
        }
        keys.push(key);
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        match chars.next()? {
            '.' => continue,
            ']' => break,
            _ => return None,
        }
    }
    let rest: String = chars.collect();
    let rest = rest.trim();
    (rest.is_empty() || rest.starts_with('#')).then_some(keys)
}

/// How many more `[` than `]` a line opens, ignoring quoted text and comments.
fn bracket_delta(line: &str) -> i32 {
    let (mut delta, mut quote, mut escaped) = (0, None, false);
    for c in line.chars() {
        match (quote, c) {
            (Some(_), _) if escaped => escaped = false,
            (Some('"'), '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '#') => break,
            (None, '[') => delta += 1,
            (None, ']') => delta -= 1,
            _ => {}
        }
    }
    delta
}

/// A plugin with no `enabled` flag counts as enabled, which is Codex's own default.
pub fn configured_plugins(text: &str) -> Vec<ConfiguredPlugin> {
    let mut out: Vec<ConfiguredPlugin> = vec![];
    let mut current: Option<usize> = None;
    let mut open_brackets = 0;
    for line in text.lines() {
        if open_brackets > 0 {
            open_brackets = (open_brackets + bracket_delta(line)).max(0);
            continue;
        }
        if let Some(keys) = table_header(line) {
            current = None;
            if let [table, reference] = keys.as_slice() {
                if table == "plugins" {
                    if let Some((name, marketplace)) = reference.split_once('@') {
                        if is_valid_name(name) && is_valid_name(marketplace) {
                            out.push(ConfiguredPlugin {
                                name: name.into(),
                                marketplace: marketplace.into(),
                                enabled: true,
                            });
                            current = Some(out.len() - 1);
                        }
                    }
                }
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if let (Some(i), "enabled") = (current, key.trim()) {
            match value.split('#').next().unwrap_or("").trim() {
                "true" => out[i].enabled = true,
                "false" => out[i].enabled = false,
                _ => {}
            }
        }
        open_brackets = bracket_delta(value).max(0);
    }
    out
}
