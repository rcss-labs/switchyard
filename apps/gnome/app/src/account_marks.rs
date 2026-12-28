//! The small marks of the account at the top of an agent's page.

use crate::ctx::Ctx;
use crate::util::{clear_box, swatch, wrap_box};
use adw::prelude::*;
use app_core::account;
use app_core::grouping::color_name;
use app_core::state::AppState;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::{
    method, Account, AccountMark, MarkKind, ProjectColor, Session, CAPABILITY_ACCOUNT, LOCAL_HOST,
};

/// The line has this height from the start: what arrives later never resizes the terminal below.
const HEIGHT: i32 = 34;

/// Hidden only for a Core without accounts.
pub fn line() -> gtk::Button {
    let button = gtk::Button::new();
    button.set_widget_name("sy-account-marks");
    button.add_css_class("flat");
    button.set_focus_on_click(false);
    button.set_size_request(-1, HEIGHT);
    button.set_margin_start(8);
    button.set_margin_end(8);
    button.set_visible(false);
    button
}

pub fn update(button: &gtk::Button, state: &AppState, session: &Session) {
    button.set_visible(state.has(CAPABILITY_ACCOUNT));
    let marks = session
        .account
        .as_ref()
        .map(|a| account::marks(a, state.settings.as_ref()))
        .unwrap_or_default();
    let said = format!("{marks:?}");
    if button
        .child()
        .is_some_and(|c| c.widget_name() == said.as_str())
    {
        return;
    }
    // One line, whatever the names: each is cut, and the tooltip has them all.
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.set_widget_name(&said);
    let full: Vec<&str> = marks.iter().map(|m| m.words.as_str()).collect();
    let full = match full.is_empty() {
        true => "Account not known".to_string(),
        false => full.join(" \u{b7} "),
    };
    button.set_tooltip_text(Some(&full));
    if marks.is_empty() {
        row.append(&mark_words(&full, "dim-label"));
    }
    for mark in &marks {
        let one = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        if let Some(colour) = mark.colour {
            let dot = swatch(&format!("sy-project-{}", color_name(colour)));
            dot.set_valign(gtk::Align::Center);
            one.append(&dot);
        }
        one.append(&mark_words(&mark.words, ""));
        row.append(&one);
    }
    button.set_child(Some(&row));
}

fn mark_words(words: &str, css: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(words));
    label.set_xalign(0.0);
    label.add_css_class("caption");
    if !css.is_empty() {
        label.add_css_class(css);
    }
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label
}

/// Asks what account an agent would have there, and writes it into `words`.
fn ask_preview(
    ctx: &Rc<Ctx>,
    params: serde_json::Value,
    words: &gtk::Label,
    who: &str,
    current: impl FnOnce() -> bool + 'static,
    answered: impl FnOnce() + 'static,
) {
    let (words, state, who) = (words.downgrade(), Rc::downgrade(ctx), who.to_string());
    ctx.call::<Account>(method::ACCOUNTS_PREVIEW, params, move |result| {
        answered();
        let (Some(words), Some(ctx)) = (words.upgrade(), state.upgrade()) else {
            return;
        };
        if !current() {
            return;
        }
        let said = match result {
            Ok(found) => {
                let settings = ctx.controller.snapshot().settings;
                match account::line(&found, settings.as_ref()) {
                    Some(line) => format!("{who} will work as {line}"),
                    None => format!("{who} will have no account of AWS, Kubernetes or GitHub."),
                }
            }
            Err(e) => format!("Account not known: {}", e.user_message()),
        };
        words.set_text(&said);
    });
}

/// The same line on the sheet that starts several: one for each repository and computer of its
/// lines.
pub struct StartAccounts {
    pub root: gtk::Box,
    ctx: std::rc::Weak<Ctx>,
    lines: gtk::Box,
    /// (repository, host) and its label, as last asked.
    places: RefCell<Vec<((String, String), gtk::Label)>>,
}

impl StartAccounts {
    pub fn new(ctx: &Rc<Ctx>) -> Option<Rc<StartAccounts>> {
        if !ctx.controller.snapshot().has(CAPABILITY_ACCOUNT) {
            return None;
        }
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.set_widget_name("sy-start-accounts");
        root.set_visible(false);
        let lines = gtk::Box::new(gtk::Orientation::Vertical, 2);
        root.append(&lines);
        let this = Rc::new(StartAccounts {
            root,
            ctx: Rc::downgrade(ctx),
            lines,
            places: RefCell::default(),
        });
        let weak = Rc::downgrade(&this);
        this.root
            .append(&crate::insight_ui::buttons([crate::insight_ui::button(
                "Ask AWS",
                "sy-ask-aws",
                move |button| {
                    if let Some(this) = weak.upgrade() {
                        let places = this.places.borrow().clone();
                        let count = places.len();
                        let done = asking(button, count);
                        for (place, words) in places {
                            this.ask(&place, &words, true, count, done.clone());
                        }
                    }
                },
            )]));
        Some(this)
    }

    /// Only a place that is new is asked about.
    pub fn set(&self, places: Vec<(String, String)>) {
        let old = self.places.borrow().clone();
        if old.iter().map(|p| &p.0).eq(places.iter()) {
            return;
        }
        self.root.set_visible(!places.is_empty());
        clear_box(&self.lines);
        let several = places.len() > 1;
        let count = places.len();
        let now: Vec<((String, String), gtk::Label)> = places
            .into_iter()
            .map(|place| {
                let kept = old.iter().find(|(p, _)| *p == place);
                let words = match kept {
                    // Said again when it was one of one and is now one of several.
                    Some((_, words)) if (old.len() > 1) == several => words.clone(),
                    _ => {
                        let words = crate::insight_ui::text("", "caption dim-label");
                        self.ask(&place, &words, false, count, || {});
                        words
                    }
                };
                self.lines.append(&words);
                (place, words)
            })
            .collect();
        self.places.replace(now);
    }

    fn ask(
        &self,
        (repo, host): &(String, String),
        words: &gtk::Label,
        ask_aws: bool,
        count: usize,
        answered: impl FnOnce() + 'static,
    ) {
        let Some(ctx) = self.ctx.upgrade() else {
            return;
        };
        let mut params = serde_json::json!({});
        if !repo.is_empty() {
            params["repo"] = repo.as_str().into();
        }
        let elsewhere = !host.is_empty() && host != LOCAL_HOST;
        if elsewhere {
            params["host"] = host.as_str().into();
        }
        if ask_aws {
            params["ask_aws"] = true.into();
        }
        let who = match count {
            0 | 1 => "These agents".to_string(),
            _ => {
                let name = repo.trim_end_matches('/').rsplit('/').next();
                let name = name.filter(|n| !n.is_empty()).unwrap_or("no repository");
                let on = match elsewhere {
                    true => format!(" on {host}"),
                    false => String::new(),
                };
                app_core::copies::visible(&format!("In {name}{on}, an agent"))
            }
        };
        ask_preview(&ctx, params, words, &who, || true, answered);
    }
}

/// Whether AWS is asked too, and what to call when the answer is there.
type Ask = dyn Fn(bool, Box<dyn FnOnce()>);

/// The button is off while AWS is asked; on again after `answers` answers.
fn asking(button: &gtk::Button, answers: usize) -> impl Fn() + Clone + 'static {
    button.set_sensitive(false);
    button.set_label("Asking AWS\u{2026}");
    let left = Rc::new(Cell::new(answers));
    let button = button.downgrade();
    move || {
        left.set(left.get().saturating_sub(1));
        if let Some(button) = button.upgrade().filter(|_| left.get() == 0) {
            button.set_label("Ask AWS");
            button.set_sensitive(true);
        }
    }
}

/// "This agent will work as ..." on the sheet of a new agent. AWS is asked only on the button.
pub fn preview(
    ctx: &Rc<Ctx>,
    repo: &adw::EntryRow,
    host: &adw::ComboRow,
    hosts: Rc<RefCell<Vec<String>>>,
) -> Option<gtk::Box> {
    let source = repo.downgrade();
    let folder = Rc::new(move || {
        source
            .upgrade()
            .map(|r| r.text().to_string())
            .unwrap_or_default()
    });
    preview_of(ctx, std::slice::from_ref(repo), None, folder, host, hosts)
}

/// As `preview`, for a sheet that has places to work in: asked about `folder`, which is what the chosen place
/// works in (nothing for a scratch folder), and asked again when one of `fields` or the `place` changes.
pub fn preview_of(
    ctx: &Rc<Ctx>,
    fields: &[adw::EntryRow],
    place: Option<&adw::ComboRow>,
    folder_of: Rc<dyn Fn() -> String>,
    host: &adw::ComboRow,
    hosts: Rc<RefCell<Vec<String>>>,
) -> Option<gtk::Box> {
    if !ctx.controller.snapshot().has(CAPABILITY_ACCOUNT) {
        return None;
    }
    let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
    root.set_widget_name("sy-account-preview");
    let words = crate::insight_ui::text("", "caption dim-label");
    root.append(&words);
    let asked = Rc::new(Cell::new(0u64));
    let ask: Rc<Ask> = Rc::new({
        let ctx = Rc::downgrade(ctx);
        let (host, words) = (host.downgrade(), words.downgrade());
        move |ask_aws, answered: Box<dyn FnOnce()>| {
            let (Some(ctx), Some(host)) = (ctx.upgrade(), host.upgrade()) else {
                return;
            };
            let mut params = serde_json::json!({});
            let folder = folder_of().trim().to_string();
            if !folder.is_empty() {
                params["repo"] = folder.into();
            }
            let chosen = hosts.borrow().get(host.selected() as usize).cloned();
            if let Some(chosen) = chosen.filter(|h| !h.is_empty() && h != LOCAL_HOST) {
                params["host"] = chosen.into();
            }
            if ask_aws {
                params["ask_aws"] = true.into();
            }
            let number = asked.get() + 1;
            asked.set(number);
            let asked = asked.clone();
            let Some(words) = words.upgrade() else {
                return;
            };
            // An older answer is about another folder.
            let current = move || asked.get() == number;
            ask_preview(&ctx, params, &words, "This agent", current, answered);
        }
    });
    // Not for every letter that is typed.
    let waiting: Rc<Cell<u64>> = Rc::default();
    let later = {
        let ask = ask.clone();
        move || {
            let turn = waiting.get() + 1;
            waiting.set(turn);
            let (waiting, ask) = (waiting.clone(), ask.clone());
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                if waiting.get() == turn {
                    ask(false, Box::new(|| {}));
                }
            });
        }
    };
    for field in fields {
        let typed = later.clone();
        field.connect_changed(move |_| typed());
    }
    if let Some(place) = place {
        let moved = later.clone();
        place.connect_selected_notify(move |_| moved());
    }
    host.connect_selected_notify(move |_| later());
    let again = ask.clone();
    root.append(&crate::insight_ui::buttons([crate::insight_ui::button(
        "Ask AWS",
        "sy-ask-aws",
        move |button| again(true, Box::new(asking(button, 1))),
    )]));
    ask(false, Box::new(|| {}));
    Some(root)
}

const KINDS: [(MarkKind, &str); 3] = [
    (MarkKind::AwsAccount, "AWS account"),
    (MarkKind::KubeContext, "Kubernetes context"),
    (MarkKind::GithubLogin, "GitHub login"),
];

struct MarkRow {
    root: gtk::Box,
    kind: gtk::DropDown,
    value: gtk::Entry,
    name: gtk::Entry,
    colour: gtk::DropDown,
}

/// The owner's names and colours for accounts, in the settings.
#[derive(Clone)]
pub struct MarksEditor {
    pub root: gtk::Box,
    list: gtk::Box,
    rows: Rc<RefCell<Vec<Rc<MarkRow>>>>,
}

impl MarksEditor {
    pub fn new(marks: &[AccountMark]) -> MarksEditor {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.set_widget_name("sy-mark-editor");
        root.append(&crate::insight_ui::text(
            "Names and colours of accounts",
            "heading",
        ));
        let list = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.append(&list);
        let editor = MarksEditor {
            root,
            list,
            rows: Rc::default(),
        };
        for mark in marks {
            editor.add(Some(mark));
        }
        let again = editor.clone();
        editor
            .root
            .append(&crate::insight_ui::buttons([crate::insight_ui::button(
                "Add a name",
                "sy-mark-add",
                move |_| again.add(None),
            )]));
        editor
    }

    fn add(&self, mark: Option<&AccountMark>) {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.set_widget_name("sy-mark");
        root.add_css_class("card");
        root.add_css_class("sy-insight-card");
        let kind = gtk::DropDown::from_strings(&KINDS.map(|k| k.1));
        let colours: Vec<&str> = ProjectColor::ALL.iter().map(|c| color_name(*c)).collect();
        let colour = gtk::DropDown::from_strings(&colours);
        let choices = wrap_box(6, 4);
        choices.append(&kind);
        choices.append(&colour);
        root.append(&choices);
        let entry = |words: &str, text: &str| {
            let entry = gtk::Entry::new();
            entry.set_placeholder_text(Some(words));
            entry.set_width_chars(1);
            entry.set_text(text);
            root.append(&entry);
            entry
        };
        let value = entry(
            "Account number, context or login",
            mark.map_or("", |m| &m.value),
        );
        let name = entry("Your name for it", mark.map_or("", |m| &m.name));
        if let Some(mark) = mark {
            let at = KINDS.iter().position(|k| k.0 == mark.kind).unwrap_or(0);
            kind.set_selected(at as u32);
            let at = ProjectColor::ALL.iter().position(|c| *c == mark.colour);
            colour.set_selected(at.unwrap_or(0) as u32);
        }
        let row = Rc::new(MarkRow {
            root: root.clone(),
            kind,
            value,
            name,
            colour,
        });
        let (rows, list, weak) = (
            Rc::downgrade(&self.rows),
            self.list.downgrade(),
            Rc::downgrade(&row),
        );
        root.append(&crate::insight_ui::buttons([crate::insight_ui::button(
            "Remove",
            "sy-mark-remove",
            move |_| {
                let (Some(rows), Some(list), Some(row)) =
                    (rows.upgrade(), list.upgrade(), weak.upgrade())
                else {
                    return;
                };
                rows.borrow_mut().retain(|r| !Rc::ptr_eq(r, &row));
                list.remove(&row.root);
            },
        )]));
        self.list.append(&root);
        self.rows.borrow_mut().push(row);
    }

    /// A row says one of the two only: it is not kept, and that is said.
    pub fn incomplete(&self) -> bool {
        self.rows
            .borrow()
            .iter()
            .any(|row| row.value.text().trim().is_empty() != row.name.text().trim().is_empty())
    }

    /// The rows that say both what and how it is called.
    pub fn marks(&self) -> Vec<AccountMark> {
        let rows = self.rows.borrow().clone();
        rows.iter()
            .filter_map(|row| {
                let value = row.value.text().trim().to_string();
                let name = row.name.text().trim().to_string();
                (!value.is_empty() && !name.is_empty()).then(|| AccountMark {
                    kind: KINDS[row.kind.selected() as usize % KINDS.len()].0,
                    value,
                    name,
                    colour: ProjectColor::ALL
                        [row.colour.selected() as usize % ProjectColor::ALL.len()],
                })
            })
            .collect()
    }
}
