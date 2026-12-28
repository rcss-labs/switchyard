//! Templates (docs/api.md, "Templates"): the blanks in `{braces}`, what one use of a template
//! sends, and the list in Settings with what was changed there and not saved. No GTK and no I/O.

use crate::api_types::Template;
use crate::viewmodel::agent_kind_label;
use serde_json::Value;
use std::collections::BTreeMap;
use switchyard_proto::*;

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    Filled(String),
    Blank(String),
}

/// The names of the blanks, each once, in the order they first appear.
pub fn blank_names(text: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    split(text)
        .into_iter()
        .filter_map(|(_, name)| name.filter(|name| seen.insert(name.to_string())))
        .map(|name| name.to_string())
        .collect()
}

/// The text cut at its blanks. Only the text given here is looked through, once.
pub fn parts(text: &str, values: &BTreeMap<String, String>) -> Vec<Part> {
    split(text)
        .into_iter()
        .map(|(piece, name)| match name {
            None => Part::Text(piece.to_string()),
            Some(name) => match values.get(name) {
                Some(value) => Part::Filled(value.clone()),
                None => Part::Blank(name.to_string()),
            },
        })
        .collect()
}

/// A blank with no value stays as it is written.
pub fn fill(text: &str, values: &BTreeMap<String, String>) -> String {
    parts(text, values)
        .into_iter()
        .map(|part| match part {
            Part::Text(t) | Part::Filled(t) => t,
            Part::Blank(name) => format!("{{{name}}}"),
        })
        .collect()
}

/// The branch of a ticket with no pattern: `DO-4631-dev-mongo-to-docdb`.
pub fn branch_for_item(item: &SourceItem) -> String {
    let slug = |text: &str| {
        text.split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join("-")
    };
    let mut name = slug(&number(item).unwrap_or_default());
    if item.source == SourceKind::Aws {
        // The id is an ARN or holds an account: the branch says only which of the two it is.
        let what = if item.external_id.starts_with("cost/") {
            "cost"
        } else {
            "alarm"
        };
        name = what.to_string();
    }
    if item.source == SourceKind::Yumdrake {
        // A bare number names nothing.
        name = format!("run-{name}");
    }
    for word in slug(&item.title).to_lowercase().split('-') {
        if name.len() + 1 + word.len() > 50 {
            break;
        }
        if !name.is_empty() && !word.is_empty() {
            name.push('-');
        }
        name.push_str(word);
    }
    name
}

/// One use of a template: what a ticket fills by itself and what the owner types.
#[derive(Debug, Clone, PartialEq)]
pub struct Fill {
    pub template: Template,
    /// What the owner types, by blank.
    pub values: BTreeMap<String, String>,
    ticket: BTreeMap<String, String>,
    /// `{ticket}` is a title, not a number.
    titled: bool,
}

impl Fill {
    /// `keeping`: what was typed for another template, which stays for blanks of the same name.
    pub fn new(template: &Template, item: Option<&SourceItem>, keeping: Option<&Fill>) -> Fill {
        let mut ticket = BTreeMap::new();
        if let Some(item) = item {
            let description = item
                .detail
                .as_ref()
                .and_then(|d| d.sections.iter().find(|s| s.title == "Description"))
                .and_then(|s| s.markdown.clone())
                .unwrap_or_else(|| item.body.clone());
            ticket.insert("title".to_string(), item.title.clone());
            // What AWS wrote is not the owner's and would stand in the first prompt unfenced.
            let description = match item.source {
                SourceKind::Aws => String::new(),
                _ => description,
            };
            ticket.insert("description".to_string(), description);
            // An alarm or a cost has no number: its title names it.
            let named = match item.source {
                SourceKind::Aws => Some(item.title.clone()),
                _ => number(item),
            };
            if let Some(number) = named {
                ticket.insert("ticket".to_string(), number);
            }
            if !item.url.is_empty() {
                ticket.insert("link".to_string(), item.url.clone());
                if item.source == SourceKind::Github && item.url.contains("/pull/") {
                    ticket.insert("pull request".to_string(), item.url.clone());
                }
            }
        }
        Fill {
            template: template.clone(),
            values: keeping.map(|f| f.values.clone()).unwrap_or_default(),
            ticket,
            titled: item.is_some_and(|i| i.source == SourceKind::Aws),
        }
    }

    /// The blanks the owner fills.
    pub fn blanks(&self) -> Vec<String> {
        let pattern = self.template.branch_pattern.as_deref().unwrap_or("");
        let mut names = blank_names(&format!("{}\n{pattern}", self.template.first_prompt));
        names.retain(|name| !self.ticket.contains_key(name));
        names
    }

    /// What every filled blank stands for.
    pub fn filled(&self) -> BTreeMap<String, String> {
        let mut all: BTreeMap<String, String> = self.values.clone();
        all.retain(|_, value| !value.trim().is_empty());
        // What the ticket says of itself wins.
        all.extend(self.ticket.clone());
        all
    }

    pub fn is_complete(&self) -> bool {
        let filled = self.filled();
        self.blanks().iter().all(|name| filled.contains_key(name))
    }

    pub fn message(&self) -> String {
        fill(&self.template.first_prompt, &self.filled())
    }

    /// The branch of the pattern, made of what git takes. None: no pattern, or nothing came of it.
    pub fn branch(&self) -> Option<String> {
        let pattern = self.template.branch_pattern.as_deref()?;
        let values = self.filled();
        let name: String = parts(pattern, &values)
            .into_iter()
            .map(|part| match part {
                Part::Text(t) => safe(&t, "/._-"),
                Part::Filled(t) => {
                    // A number keeps its case. An alarm's title is a title.
                    let number = values.get("ticket") == Some(&t) && !self.titled;
                    let value = if number { t } else { t.to_lowercase() };
                    safe(&value, "._").chars().take(50).collect()
                }
                Part::Blank(_) => String::new(),
            })
            .collect();
        // The cut may end in a dot or in ".lock" again.
        let short: String = git_name(&name).chars().take(100).collect();
        Some(git_name(&short)).filter(|n| !n.is_empty())
    }
}

/// The folder of "Existing folder" after a template was picked (None: no template). `from_template`
/// is the folder the earlier template put there: that one goes with it, what the owner typed stays, and
/// a folder that a template names is not the owner's typing. Returns the folder and where it came from.
pub fn folder_after_pick(
    current: &str,
    from_template: Option<&str>,
    picked: Option<&Template>,
) -> (String, Option<String>) {
    let folder = match from_template == Some(current) {
        true => String::new(),
        false => current.to_string(),
    };
    let named = picked
        .filter(|t| t.workspace == WorkspaceKind::Folder)
        .and_then(|t| t.repo_path.clone())
        .filter(|p| !p.is_empty());
    match named {
        Some(path) => (path.clone(), Some(path)),
        None => (folder, None),
    }
}

/// "Claude Code · infra · worktree".
pub fn summary(template: &Template) -> String {
    let folder = template
        .repo_path
        .as_deref()
        .and_then(|p| p.trim_end_matches('/').rsplit('/').next())
        .filter(|n| !n.is_empty());
    let place = match template.workspace {
        WorkspaceKind::Worktree => {
            folder.map_or("worktree".into(), |f| format!("{f} \u{b7} worktree"))
        }
        WorkspaceKind::Folder => folder.unwrap_or("folder").to_string(),
        WorkspaceKind::Scratch => "scratch folder".to_string(),
    };
    let agent = template.agent.map_or("Default agent", agent_kind_label);
    format!("{agent} \u{b7} {place}")
}

/// A name of a blank is a word of letters, digits, spaces, `-` and `_`, at most 64 long.
const LONGEST: usize = 64;

/// A letter written as a letter and a mark is one too. The standard library cannot tell marks.
fn is_mark(c: char) -> bool {
    matches!(c,
        '\u{300}'..='\u{36f}' | '\u{483}'..='\u{489}' | '\u{591}'..='\u{5bd}' | '\u{5bf}'
        | '\u{5c1}' | '\u{5c2}' | '\u{5c4}' | '\u{5c5}' | '\u{5c7}' | '\u{610}'..='\u{61a}'
        | '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{6d6}'..='\u{6ed}' | '\u{900}'..='\u{903}'
        | '\u{93a}'..='\u{94f}' | '\u{e31}' | '\u{e34}'..='\u{e3a}' | '\u{e47}'..='\u{e4e}'
        | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}'
        | '\u{3099}' | '\u{309a}' | '\u{fe20}'..='\u{fe2f}')
}

/// The length in bytes of the name and its `}` right after a `{`.
fn name_length(after: &str) -> Option<usize> {
    let mut word = false;
    for (count, (at, c)) in after.char_indices().enumerate() {
        if c == '}' {
            return word.then_some(at);
        }
        let letter = c.is_alphanumeric() || matches!(c, '-' | '_');
        word |= letter;
        // Looking no further keeps a text of many braces linear.
        if count >= LONGEST || !(letter || c == ' ' || is_mark(c)) {
            return None;
        }
    }
    None
}

/// The pieces of the text, each blank with its name.
fn split(text: &str) -> Vec<(&str, Option<&str>)> {
    let mut out = vec![];
    let (mut from, mut at) = (0, 0);
    while let Some(open) = text[at..].find('{').map(|i| at + i) {
        at = open + 1;
        let Some(length) = name_length(&text[at..]) else {
            continue;
        };
        if open > from {
            out.push((&text[from..open], None));
        }
        let end = at + length + 1;
        out.push((&text[open..end], Some(&text[at..at + length])));
        (from, at) = (end, end);
    }
    if from < text.len() {
        out.push((&text[from..], None));
    }
    out
}

/// "DEMO-142", "acme/infra#57", "#4812"; a Slack message has an address, not a number.
fn number(item: &SourceItem) -> Option<String> {
    let numbered = !matches!(item.source, SourceKind::Slack | SourceKind::Aws);
    (numbered && !item.external_id.is_empty()).then(|| crate::viewmodel::readable_id(item))
}

fn safe(text: &str, keeping: &str) -> String {
    text.chars()
        .map(|c| match c.is_alphanumeric() || keeping.contains(c) {
            true => c,
            false => '-',
        })
        .collect()
}

/// What git takes as a branch: no empty part, no "..", no part that starts or ends with a dot or
/// ends in ".lock".
fn git_name(name: &str) -> String {
    let joined = |text: &str, by: char| {
        let parts: Vec<&str> = text.split(by).filter(|p| !p.is_empty()).collect();
        parts.join(&by.to_string())
    };
    let trim = |text: &str| text.trim_matches(|c| c == '-' || c == '.').to_string();
    let parts = name.split('/').map(|part| {
        let mut out = trim(&joined(&joined(part, '-'), '.'));
        while let Some(shorter) = out.strip_suffix(".lock") {
            out = trim(shorter);
        }
        out
    });
    let parts: Vec<String> = parts.filter(|p| !p.is_empty()).collect();
    parts.join("/")
}

/// My draft on top of what Core has now: the fields edited here stay, the others are theirs.
fn merge(mine: &Template, base: &Template, theirs: &Template) -> Template {
    let object = |t: &Template| match serde_json::to_value(t) {
        Ok(Value::Object(o)) => Some(o),
        _ => None,
    };
    let (Some(edited), Some(before), Some(mut out)) = (object(mine), object(base), object(theirs))
    else {
        return mine.clone();
    };
    for field in edited.keys().chain(before.keys()) {
        if edited.get(field) != before.get(field) {
            match edited.get(field) {
                Some(value) => out.insert(field.clone(), value.clone()),
                None => out.remove(field),
            };
        }
    }
    serde_json::from_value(Value::Object(out)).unwrap_or_else(|_| mine.clone())
}

/// A new template, before anything is written into it.
pub fn blank_template() -> Template {
    Template {
        id: String::new(),
        name: String::new(),
        color: "grey".into(),
        agent: None,
        host: None,
        workspace: WorkspaceKind::Worktree,
        repo_path: None,
        base_branch: None,
        branch_pattern: None,
        first_prompt: String::new(),
        remote_control: None,
    }
}

/// One line of the list in Settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// A template's id, or a key of its own for one that was never saved.
    pub key: String,
    pub template: Template,
    pub unsaved: bool,
}

/// What a file holds, sorted by what an import does with it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Import {
    pub add: Vec<Template>,
    pub there: usize,
    pub unread: usize,
    /// The file is not a list of templates at all.
    pub broken: bool,
}

impl Import {
    /// What happened, after `failed` of those to add were not taken.
    pub fn report(&self, failed: usize, problem: &str) -> String {
        if self.broken {
            return "This file could not be read.".to_string();
        }
        let entries = |n: usize| if n == 1 { "entry" } else { "entries" };
        if self.add.is_empty() && self.there == 0 {
            return match self.unread {
                0 => "This file has no templates.".to_string(),
                n => format!("{n} {} could not be read.", entries(n)),
            };
        }
        let added = self.add.len() - failed;
        let mut report = format!(
            "{added} {} added",
            if added == 1 { "template" } else { "templates" }
        );
        if self.there > 0 {
            report += &format!(", {} already there", self.there);
        }
        if self.unread > 0 {
            report += &format!(", {} could not be read", self.unread);
        }
        match failed {
            0 => report + ".",
            n => format!("{report}, {n} could not be added: {problem}"),
        }
    }
}

#[derive(Debug, Clone)]
struct Gone {
    key: String,
    /// None: it was never saved.
    template: Option<Template>,
    draft: Option<Template>,
    /// The order before the delete, to put it back.
    order: Vec<String>,
}

/// The templates of Core and what was changed here and not saved yet.
#[derive(Debug, Default)]
pub struct Editing {
    list: Vec<Template>,
    pub selection: Option<String>,
    /// Edits not saved yet, by row.
    drafts: BTreeMap<String, Template>,
    new_keys: Vec<String>,
    /// The rows being saved: one save of a row at a time, or a new one would be made twice.
    saving: Vec<String>,
    deleting: Vec<Gone>,
    /// Every delete of the visit, the last one at the end.
    gone: Vec<Gone>,
    undoing: bool,
    pub problem: Option<String>,
    made: u32,
}

impl Editing {
    pub fn list(&self) -> &[Template] {
        &self.list
    }

    /// The saved ones, then the new ones.
    pub fn rows(&self) -> Vec<Row> {
        let saved = self.list.iter().map(|t| Row {
            key: t.id.clone(),
            template: self.drafts.get(&t.id).unwrap_or(t).clone(),
            unsaved: self.drafts.contains_key(&t.id),
        });
        let new = self.new_keys.iter().filter_map(|key| {
            self.drafts.get(key).map(|t| Row {
                key: key.clone(),
                template: t.clone(),
                unsaved: true,
            })
        });
        saved.chain(new).collect()
    }

    pub fn shown(&self, key: &str) -> Option<&Template> {
        self.drafts
            .get(key)
            .or_else(|| self.list.iter().find(|t| t.id == key))
    }

    pub fn is_unsaved(&self, key: &str) -> bool {
        self.drafts.contains_key(key)
    }

    pub fn is_saving(&self, key: &str) -> bool {
        self.saving.iter().any(|k| k == key)
    }

    pub fn edit(&mut self, key: &str, template: Template) {
        if self.list.iter().any(|t| t.id == key && *t == template) {
            self.drafts.remove(key);
        } else {
            self.drafts.insert(key.to_string(), template);
        }
    }

    pub fn add(&mut self, template: Template) -> String {
        self.made += 1;
        let key = format!("new-{}", self.made);
        self.drafts.insert(key.clone(), template);
        self.new_keys.push(key.clone());
        self.selection = Some(key.clone());
        self.problem = None;
        key
    }

    pub fn revert(&mut self, key: &str) {
        self.drafts.remove(key);
        self.problem = None;
        if !self.new_keys.iter().any(|k| k == key) {
            return;
        }
        self.new_keys.retain(|k| k != key);
        if self.selection.as_deref() == Some(key) {
            self.selection = self.list.first().map(|t| t.id.clone());
        }
    }

    /// What `templates.save` is to be sent, when there is something to save and none is on its way.
    pub fn begin_save(&mut self, key: &str) -> Option<Template> {
        if self.is_saving(key) {
            return None;
        }
        let draft = self.drafts.get(key)?.clone();
        self.saving.push(key.to_string());
        self.problem = None;
        Some(draft)
    }

    pub fn saved(&mut self, key: &str, sent: &Template, result: Result<Template, String>) {
        self.saving.retain(|k| k != key);
        let saved = match result {
            Ok(saved) => saved,
            Err(problem) => {
                self.problem = Some(problem);
                return;
            }
        };
        self.upsert(saved.clone());
        let is_new = self.new_keys.iter().any(|k| k == key);
        if self.drafts.get(key) == Some(sent) {
            self.drafts.remove(key);
        } else if is_new {
            // What was typed while it was on its way is still to be saved.
            if let Some(mut later) = self.drafts.remove(key) {
                later.id = saved.id.clone();
                self.drafts.insert(saved.id.clone(), later);
            }
        }
        self.new_keys.retain(|k| k != key);
        if self.selection.as_deref() == Some(key) {
            self.selection = Some(saved.id);
        }
    }

    /// The list as Core has it now.
    pub fn take(&mut self, new: &[Template]) {
        let edited: Vec<String> = self
            .drafts
            .keys()
            .filter(|k| !self.new_keys.contains(k))
            .filter(|k| !self.deleting.iter().any(|g| &g.key == *k))
            .cloned()
            .collect();
        for key in edited {
            let Some(old) = self.list.iter().find(|t| t.id == key).cloned() else {
                continue;
            };
            let Some(mine) = self.drafts.get(&key).cloned() else {
                continue;
            };
            match new.iter().find(|t| t.id == key) {
                Some(theirs) if *theirs == old => {}
                Some(theirs) => {
                    let merged = merge(&mine, &old, theirs);
                    if merged == *theirs {
                        self.drafts.remove(&key);
                    } else {
                        self.drafts.insert(key, merged);
                    }
                }
                None => {
                    let mut copy = mine;
                    copy.id = String::new();
                    self.drafts.remove(&key);
                    let selected = self.selection.clone();
                    let made = self.add(copy);
                    self.selection = match selected {
                        Some(s) if s == key => Some(made),
                        other => other,
                    };
                    self.problem = Some(format!(
                        "\u{201c}{}\u{201d} was deleted elsewhere. Your edits are kept as a new template.",
                        old.name
                    ));
                }
            }
        }
        let there = |id: &String| new.iter().any(|t| &t.id == id) || self.new_keys.contains(id);
        if !self.selection.as_ref().is_some_and(there) {
            let at = self
                .selection
                .as_ref()
                .and_then(|id| self.list.iter().position(|t| &t.id == id))
                .unwrap_or(0);
            self.selection = new
                .get(at.min(new.len().saturating_sub(1)))
                .map(|t| t.id.clone());
        }
        self.list = new.to_vec();
    }

    /// The id to give `templates.delete`; a new one goes at once and answers None.
    pub fn begin_delete(&mut self, key: &str) -> Option<String> {
        // One on its way to Core for the first time would come back with the answer.
        if self.is_saving(key) {
            return None;
        }
        if self.new_keys.iter().any(|k| k == key) {
            // One with nothing written into it is not worth an "Undo".
            if let Some(draft) = self.drafts.get(key).filter(|d| **d != blank_template()) {
                self.gone.push(Gone {
                    key: key.to_string(),
                    template: None,
                    draft: Some(draft.clone()),
                    order: vec![],
                });
            }
            self.revert(key);
            return None;
        }
        let template = self.list.iter().find(|t| t.id == key)?.clone();
        if self.deleting.iter().any(|g| g.key == key) {
            return None;
        }
        self.problem = None;
        self.deleting.push(Gone {
            key: key.to_string(),
            template: Some(template),
            draft: self.drafts.get(key).cloned(),
            order: self.list.iter().map(|t| t.id.clone()).collect(),
        });
        Some(key.to_string())
    }

    pub fn deleted(&mut self, id: &str, result: Result<(), String>) {
        let Some(at) = self.deleting.iter().position(|g| g.key == id) else {
            return;
        };
        let gone = self.deleting.remove(at);
        if let Err(problem) = result {
            self.problem = Some(problem);
            return;
        }
        self.gone.push(gone);
        self.drafts.remove(id);
        let rest: Vec<Template> = self.list.iter().filter(|t| t.id != id).cloned().collect();
        self.take(&rest);
    }

    /// What "Undo" brings back next.
    pub fn undo_name(&self) -> Option<String> {
        let last = self.gone.last()?;
        let template = last.draft.as_ref().or(last.template.as_ref())?;
        Some(template.name.clone())
    }

    /// The template to save again; None when nothing has to be asked of Core.
    pub fn begin_undo(&mut self) -> Option<Template> {
        if self.undoing {
            return None;
        }
        if let Some(template) = &self.gone.last()?.template {
            self.undoing = true;
            return Some(template.clone());
        }
        let last = self.gone.pop()?;
        self.drafts.insert(last.key.clone(), last.draft?);
        self.new_keys.push(last.key.clone());
        self.selection = Some(last.key);
        None
    }

    fn upsert(&mut self, template: Template) {
        match self.list.iter_mut().find(|t| t.id == template.id) {
            Some(known) => *known = template,
            None => self.list.push(template),
        }
    }

    /// The order to give `templates.sort`.
    pub fn undone(&mut self, result: Result<Template, String>) -> Option<Vec<String>> {
        if !std::mem::take(&mut self.undoing) {
            return None;
        }
        let saved = match result {
            Ok(saved) => saved,
            Err(problem) => {
                self.problem = Some(problem);
                return None;
            }
        };
        let last = self.gone.pop()?;
        self.upsert(saved);
        self.list.sort_by_key(|t| {
            let place = last.order.iter().position(|id| *id == t.id);
            place.unwrap_or(last.order.len())
        });
        if let Some(draft) = last.draft {
            self.drafts.insert(last.key.clone(), draft);
        }
        self.selection = Some(last.key);
        Some(last.order)
    }

    pub fn duplicate(&self, key: &str) -> Option<Template> {
        let mut copy = self.shown(key)?.clone();
        copy.id = String::new();
        copy.name = format!("{} copy", copy.name).chars().take(100).collect();
        Some(copy)
    }

    /// The order after the saved template `id` was put at `to`; None when nothing moves.
    pub fn moved(&self, id: &str, to: usize) -> Option<Vec<String>> {
        let mut order: Vec<String> = self.list.iter().map(|t| t.id.clone()).collect();
        let from = order.iter().position(|i| i == id)?;
        let moved = order.remove(from);
        let to = to.min(order.len());
        order.insert(to, moved);
        (to != from).then_some(order)
    }

    pub fn export(&self) -> String {
        serde_json::to_string_pretty(&self.list).unwrap_or_default()
    }

    /// Adds what is not there yet and never changes a template that is.
    pub fn import(&self, file: &str) -> Import {
        let mut import = Import::default();
        let Ok(entries) = serde_json::from_str::<Vec<Value>>(file) else {
            import.broken = true;
            return import;
        };
        for entry in entries {
            let Ok(mut template) = serde_json::from_value::<Template>(entry) else {
                import.unread += 1;
                continue;
            };
            let same = self.list.iter().any(|t| {
                let mut same = template.clone();
                same.id = t.id.clone();
                same == *t
            });
            if same {
                import.there += 1;
                continue;
            }
            let taken = self.list.iter().chain(&import.add);
            if taken.into_iter().any(|t| t.id == template.id) {
                template.id = String::new();
            }
            import.add.push(template);
        }
        import
    }

    /// What quitting would lose, one sentence each.
    pub fn unsaved(&self) -> Vec<String> {
        self.rows()
            .into_iter()
            .filter(|row| row.unsaved && row.template != blank_template())
            .map(|row| match row.template.name.is_empty() {
                true => "A new template is not saved.".to_string(),
                false => format!(
                    "The template \u{201c}{}\u{201d} is not saved.",
                    row.template.name
                ),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn template(id: &str, name: &str, prompt: &str) -> Template {
        Template {
            id: id.into(),
            name: name.into(),
            color: "grey".into(),
            agent: None,
            host: None,
            workspace: WorkspaceKind::Worktree,
            repo_path: None,
            base_branch: None,
            branch_pattern: None,
            first_prompt: prompt.into(),
            remote_control: None,
        }
    }

    fn item(id: &str, number: &str, title: &str) -> SourceItem {
        SourceItem {
            id: id.into(),
            source: SourceKind::Jira,
            external_id: number.into(),
            title: title.into(),
            body: "The body {not a blank}".into(),
            url: format!("https://acme.atlassian.net/browse/{number}"),
            status: "To Do".into(),
            updated_at: Utc::now(),
            seen: true,
            dismissed: false,
            session_id: None,
            changes: vec![],
            detail: None,
        }
    }

    #[test]
    fn a_blank_is_a_word_between_braces() {
        assert_eq!(
            blank_names("{ticket} {pull request} {a-b_c} {ticket} {שם} {cafe\u{301}}"),
            ["ticket", "pull request", "a-b_c", "שם", "cafe\u{301}"]
        );
        assert!(blank_names("{} { } {\"a\": 1} {x.y} {a\nb} {{").is_empty());
        assert_eq!(blank_names("{{area}}"), ["area"]);
        // What `templates.from_session` puts in stays text.
        assert!(blank_names("{\u{200b}ticket}").is_empty());
    }

    #[test]
    fn a_huge_text_of_open_braces_is_parsed_in_one_pass() {
        let text = "{".repeat(200_000) + &"a".repeat(200_000);
        let started = std::time::Instant::now();
        assert!(blank_names(&text).is_empty());
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn braces_of_a_value_are_not_filled_again() {
        let values = map(&[("a", "{b}"), ("b", "no")]);
        assert_eq!(fill("x {a} {c}", &values), "x {b} {c}");
    }

    #[test]
    fn a_ticket_fills_its_own_blanks_and_typed_words_the_rest() {
        let t = template("1", "Fix", "{ticket}: {title}\n{description}\n{area}");
        let ticket = item("i", "DO-7", "Alarm");
        let mut fill = Fill::new(&t, Some(&ticket), None);
        assert_eq!(fill.blanks(), ["area"]);
        assert!(!fill.is_complete());
        fill.values = map(&[("area", "network"), ("ticket", "OTHER")]);
        assert!(fill.is_complete());
        assert_eq!(
            fill.message(),
            "DO-7: Alarm\nThe body {not a blank}\nnetwork"
        );
        // A pull request's blank has no value from a Jira ticket.
        let t = template("2", "Review", "{pull request}");
        assert_eq!(
            Fill::new(&t, Some(&ticket), None).blanks(),
            ["pull request"]
        );
    }

    #[test]
    fn typed_words_stay_for_a_blank_of_the_same_name() {
        let first = template("1", "A", "{area}");
        let second = template("2", "B", "{area} {more}");
        let mut fill = Fill::new(&first, None, None);
        fill.values = map(&[("area", "network")]);
        let next = Fill::new(&second, None, Some(&fill));
        assert_eq!(next.blanks(), ["area", "more"]);
        assert_eq!(next.filled(), map(&[("area", "network")]));
        let back = Fill::new(&first, None, Some(&next));
        assert!(back.is_complete());
    }

    #[test]
    fn a_branch_of_a_pattern_is_a_name_git_takes() {
        let mut t = template("1", "Fix", "");
        t.branch_pattern = Some("fix/{ticket}-{title}".into());
        let ticket = item("i", "DO-7", "..Add: the ALARM?? .lock");
        assert_eq!(
            Fill::new(&t, Some(&ticket), None).branch().as_deref(),
            Some("fix/DO-7-.add-the-alarm")
        );
        let long = item("i", "DO-7", &"word.".repeat(80));
        let branch = Fill::new(&t, Some(&long), None).branch().unwrap();
        assert!(branch.len() <= 100 && !branch.ends_with('.') && !branch.contains(".."));
        t.branch_pattern = Some("//..//{nothing}".into());
        assert_eq!(Fill::new(&t, Some(&ticket), None).branch(), None);
        assert_eq!(
            branch_for_item(&item("i", "DO-4631", "Dev Mongo to DocDB")),
            "DO-4631-dev-mongo-to-docdb"
        );
    }

    #[test]
    fn a_folder_of_a_template_goes_with_it_and_a_typed_one_stays() {
        let mut named = template("1", "F", "");
        named.workspace = WorkspaceKind::Folder;
        named.repo_path = Some("/srv/x".into());
        let mut unnamed = template("2", "G", "");
        unnamed.workspace = WorkspaceKind::Folder;
        let (folder, from) = folder_after_pick("", None, Some(&named));
        assert_eq!(
            (folder.as_str(), from.as_deref()),
            ("/srv/x", Some("/srv/x"))
        );
        // Another template that names none, or none at all: the template's folder goes.
        assert_eq!(
            folder_after_pick(&folder, from.as_deref(), Some(&unnamed)),
            (String::new(), None)
        );
        assert_eq!(
            folder_after_pick(&folder, from.as_deref(), None),
            (String::new(), None)
        );
        // What the owner typed over it, or alone, stays.
        assert_eq!(
            folder_after_pick("/mine", from.as_deref(), Some(&unnamed)),
            ("/mine".into(), None)
        );
        assert_eq!(
            folder_after_pick("/mine", None, None),
            ("/mine".into(), None)
        );
    }

    fn editing() -> Editing {
        let mut editing = Editing::default();
        editing.take(&[
            template("1", "One", "a"),
            template("2", "Two", "b"),
            template("3", "Three", "c"),
        ]);
        editing
    }

    fn renamed(editing: &Editing, key: &str, name: &str) -> Template {
        Template {
            name: name.into(),
            ..editing.shown(key).unwrap().clone()
        }
    }

    #[test]
    fn save_pressed_twice_sends_one_template() {
        let mut editing = editing();
        let key = editing.add(template("", "New", "x"));
        let sent = editing.begin_save(&key).unwrap();
        assert_eq!(editing.begin_save(&key), None);
        let saved = Template {
            id: "9".into(),
            ..sent.clone()
        };
        // Core's event may come before its answer.
        let mut list = editing.list().to_vec();
        list.push(saved.clone());
        editing.take(&list);
        editing.saved(&key, &sent, Ok(saved));
        assert_eq!(editing.rows().len(), 4);
        assert_eq!(editing.selection.as_deref(), Some("9"));
        assert!(!editing.is_unsaved("9"));
    }

    #[test]
    fn what_was_typed_during_a_save_is_still_to_be_saved() {
        let mut editing = editing();
        let key = editing.add(template("", "New", "x"));
        let sent = editing.begin_save(&key).unwrap();
        editing.edit(&key, template("", "Newer", "x"));
        let saved = Template {
            id: "9".into(),
            ..sent.clone()
        };
        editing.saved(&key, &sent, Ok(saved));
        assert_eq!(editing.shown("9").unwrap().name, "Newer");
        assert!(editing.is_unsaved("9"));
        assert_eq!(editing.begin_save("9").unwrap().id, "9");
    }

    #[test]
    fn a_change_from_elsewhere_keeps_what_was_edited_here_and_nothing_else() {
        let mut editing = editing();
        editing.edit("1", renamed(&editing, "1", "Mine"));
        let mut theirs = editing.list().to_vec();
        theirs[0].name = "Theirs".into();
        theirs[0].first_prompt = "changed elsewhere".into();
        editing.take(&theirs);
        let sent = editing.begin_save("1").unwrap();
        assert_eq!(sent.name, "Mine");
        assert_eq!(sent.first_prompt, "changed elsewhere");
    }

    #[test]
    fn a_template_deleted_elsewhere_is_said_and_the_edits_are_kept() {
        let mut editing = editing();
        editing.selection = Some("2".into());
        editing.edit("2", renamed(&editing, "2", "Mine"));
        let without: Vec<Template> = editing
            .list()
            .iter()
            .filter(|t| t.id != "2")
            .cloned()
            .collect();
        editing.take(&without);
        assert!(editing.problem.as_deref().unwrap().contains("Two"));
        let key = editing.selection.clone().unwrap();
        assert_eq!(editing.shown(&key).unwrap().name, "Mine");
        assert_eq!(editing.shown(&key).unwrap().id, "");
    }

    fn delete(editing: &mut Editing, key: &str) {
        if let Some(id) = editing.begin_delete(key) {
            let mut list = editing.list().to_vec();
            list.retain(|t| t.id != id);
            editing.take(&list);
            editing.deleted(&id, Ok(()));
        }
    }

    #[test]
    fn every_delete_of_a_visit_can_be_undone() {
        let mut editing = editing();
        editing.edit("2", renamed(&editing, "2", "Edited"));
        delete(&mut editing, "2");
        delete(&mut editing, "1");
        let new = editing.add(template("", "Scrap", "x"));
        delete(&mut editing, &new);
        assert_eq!(editing.undo_name().as_deref(), Some("Scrap"));
        assert_eq!(editing.begin_undo(), None);
        assert_eq!(editing.rows().last().unwrap().template.name, "Scrap");
        let one = editing.begin_undo().unwrap();
        assert_eq!(one.id, "1");
        assert_eq!(editing.begin_undo(), None, "one at a time");
        assert_eq!(editing.undone(Ok(one)).unwrap(), ["1", "3"]);
        let two = editing.begin_undo().unwrap();
        assert_eq!(editing.undone(Ok(two)).unwrap(), ["1", "2", "3"]);
        assert_eq!(editing.shown("2").unwrap().name, "Edited");
        assert_eq!(editing.undo_name(), None);
    }

    #[test]
    fn an_import_adds_what_is_new_and_says_what_it_could_not_read() {
        let editing = editing();
        let mut changed = editing.list()[0].clone();
        changed.first_prompt = "other".into();
        let file = serde_json::json!([
            editing.list()[1],
            changed,
            {"name": "Later", "workspace": "cloud"},
            7,
        ])
        .to_string();
        let import = editing.import(&file);
        assert_eq!((import.there, import.unread, import.add.len()), (1, 2, 1));
        assert_eq!(import.add[0].id, "", "never over a template that is there");
        assert_eq!(
            import.report(0, ""),
            "1 template added, 1 already there, 2 could not be read."
        );
        assert_eq!(
            editing.import("nonsense").report(0, ""),
            "This file could not be read."
        );
        assert_eq!(
            editing.import(&editing.export()).there,
            3,
            "its own export is all there"
        );
    }

    #[test]
    fn many_different_blanks_are_found_in_time() {
        let text: String = (0..200_000).map(|n| format!("{{b{n}}} ")).collect();
        let started = std::time::Instant::now();
        assert_eq!(blank_names(&text).len(), 200_000);
        assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    }

    #[test]
    fn a_template_is_not_deleted_while_it_is_first_saved() {
        let mut editing = editing();
        let mut new = blank_template();
        new.name = "New one".into();
        let key = editing.add(new);
        let sent = editing.begin_save(&key).unwrap();
        assert_eq!(editing.begin_delete(&key), None);
        assert!(
            editing.is_unsaved(&key),
            "not taken away: it would come back"
        );
        let mut saved = sent.clone();
        saved.id = "made".into();
        editing.saved(&key, &sent, Ok(saved));
        assert_eq!(editing.begin_delete("made").as_deref(), Some("made"));
    }

    #[test]
    fn quitting_would_lose_unsaved_templates_but_not_an_untouched_new_one() {
        let mut editing = editing();
        editing.add(blank_template());
        assert!(editing.unsaved().is_empty());
        editing.edit("1", renamed(&editing, "1", "Mine"));
        assert_eq!(
            editing.unsaved(),
            ["The template \u{201c}Mine\u{201d} is not saved."]
        );
    }
}
